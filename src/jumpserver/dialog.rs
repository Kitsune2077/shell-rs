//! The JumpServer import wizard: the bastion and how to call its API, the
//! organization when the account has several, then the assets it may
//! connect to, one row each, to pick, name and group before they are
//! added. The rows are hosts entered through the bastion (route
//! `jumpserver`): the connection mints a connection token there, and the
//! assets' own logins are never read.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    dialog::{DialogAction, DialogClose, DialogFooter},
    form::{Field, Form},
    h_flex,
    input::{Input, InputContentType, InputEvent, InputState},
    scroll::ScrollableElement as _,
    select::{Select, SelectEvent, SelectState},
    spinner::Spinner,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zeroize::Zeroizing;

use crate::host::{
    AuthKind, ErrorMessage as _, HostDraft, HostOs, HostStore, JumpServerAuth, JumpServerRoute,
    JumpServerServerDraft, JumpServerServerId, Route, host_os_of_platform, secret_error,
};
use crate::i18n::{UiLocale, t, tn};
use crate::shared::{dismiss_form_error, form_error_notification};

use super::describe::FetchError;
use super::fetch::{
    AccountRow, AssetRow, Auth, Credentials, Fetched, JumpServerFetch, OrgChoice, Reading,
};

/// What an import added, for the workspace to count and report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportOutcome {
    pub hosts: usize,
    /// Whether some of it did not reach the database: that is reported on
    /// its own, so the import does not also claim success.
    pub failed: bool,
}

/// What runs once an import has been written.
pub type ImportHandler = Rc<dyn Fn(ImportOutcome, &mut Window, &mut App)>;

/// Every row is this tall: `uniform_list` measures the first and lays the
/// rest out alike, so rows without inputs must not be shorter.
const ROW_HEIGHT: f32 = 2.75;

/// How a row of the preview stands: one asset at one account, with what
/// the user made of it.
struct Row {
    asset: AssetRow,
    account: AccountRow,
    selected: bool,
    name: String,
    group: String,
    /// A host of this source at this asset and account is already saved.
    existing: bool,
}

impl Row {
    fn will_import(&self) -> bool {
        self.selected && !self.existing
    }
}

/// A row's inputs, made the first time the row is drawn: a bastion can
/// name thousands of assets, and each input holds window listeners of its
/// own.
struct RowEditors {
    name: Entity<InputState>,
    group: Entity<InputState>,
    _subscriptions: [Subscription; 2],
}

/// Which step of the wizard the dialog shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// The bastion and its login.
    Form,
    /// The organization, when the account has several.
    Orgs,
    /// The assets and accounts, checked and named.
    Preview,
}

/// Where reading the bastion stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Working {
    Orgs,
    Assets,
}

pub struct JumpServerDialog {
    store: Entity<HostStore>,
    fetcher: Arc<dyn JumpServerFetch>,
    step: Step,
    working: Option<Working>,
    /// How far the read of the assets has come: the list, then `12 / 534`.
    progress: Option<Reading>,
    /// What went wrong, said under the form.
    error: Option<SharedString>,
    /// The saved sources, by id, as the 源 field offers them; the new one
    /// stands at its top.
    sources: Vec<JumpServerServerId>,
    source: Entity<SelectState<Vec<SharedString>>>,
    /// The saved source the form shows, when one is picked.
    chosen: Option<JumpServerServerId>,
    url: Entity<InputState>,
    auth: Entity<SelectState<Vec<SharedString>>>,
    /// `true` for a password, `false` for an AccessKey.
    password_auth: bool,
    user: Entity<InputState>,
    secret: Entity<InputState>,
    orgs: Vec<OrgChoice>,
    org: Entity<SelectState<Vec<SharedString>>>,
    /// The group each node's id stands for.
    groups: HashMap<String, String>,
    rows: Vec<Row>,
    editors: HashMap<usize, RowEditors>,
    scroll: UniformListScrollHandle,
    _reads: Vec<Task<()>>,
    _locale: Subscription,
    _choices: [Subscription; 2],
}

impl JumpServerDialog {
    fn new(
        store: Entity<HostStore>,
        fetcher: Arc<dyn JumpServerFetch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let locale = cx.observe_global_in::<UiLocale>(window, |this, window, cx| {
            this.refresh_labels(window, cx);
        });
        let sources = store
            .read(cx)
            .jumpserver_servers()
            .iter()
            .map(|server| server.id)
            .collect();
        let source = cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));
        let auth = cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));
        let org = cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));
        // The 源 picked: its fields fill the form. The 认证方式 changed:
        // the fields under it follow.
        let source_choice = cx.subscribe_in(
            &source,
            window,
            |this, _, event: &SelectEvent<Vec<SharedString>>, window, cx| {
                if let SelectEvent::Confirm(Some(_)) = event {
                    let ix = this.source.read(cx).selected_index(cx).map(|ix| ix.row);
                    if let Some(ix) = ix {
                        this.chose_source(ix, window, cx);
                    }
                }
            },
        );
        let auth_choice = cx.subscribe(
            &auth,
            |this, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                if let SelectEvent::Confirm(Some(_)) = event {
                    let password = this
                        .auth
                        .read(cx)
                        .selected_index(cx)
                        .map(|ix| ix.row)
                        .unwrap_or(0)
                        == 0;
                    if password != this.password_auth {
                        this.password_auth = password;
                        cx.notify();
                    }
                }
            },
        );
        let mut this = Self {
            store,
            fetcher,
            step: Step::Form,
            working: None,
            progress: None,
            error: None,
            sources,
            source,
            chosen: None,
            url: cx.new(|cx| InputState::new(window, cx).placeholder("https://jms.example.com")),
            auth,
            password_auth: true,
            user: cx.new(|cx| InputState::new(window, cx)),
            secret: cx.new(|cx| InputState::new(window, cx)),
            orgs: Vec::new(),
            org,
            groups: HashMap::new(),
            rows: Vec::new(),
            editors: HashMap::new(),
            scroll: UniformListScrollHandle::new(),
            _reads: Vec::new(),
            _locale: locale,
            _choices: [source_choice, auth_choice],
        };
        this.refresh_labels(window, cx);
        this
    }

    /// The 源 and 认证方式 fields' choices, in the language of now.
    fn refresh_labels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut source_labels = vec![t!("jumpserver.form.source_new")];
        {
            let store = self.store.read(cx);
            for id in &self.sources {
                let Some(server) = store.jumpserver_server(*id) else {
                    continue;
                };
                source_labels
                    .push(source_label(server.name.as_ref(), server.org_name.as_deref()).into());
            }
        }
        self.source.update(cx, |select, cx| {
            select.set_items(source_labels, window, cx);
            select.set_selected_index(None, window, cx);
        });
        let auth_labels = vec![
            t!("jumpserver.form.auth_password"),
            t!("jumpserver.form.auth_key"),
        ];
        let chosen = (self.password_auth as usize).min(1);
        self.auth.update(cx, |select, cx| {
            select.set_items(auth_labels, window, cx);
            select.set_selected_index(Some(IndexPath::new(chosen)), window, cx);
        });
        cx.notify();
    }

    /// Fill the form from a saved source picked in the 源 field: its
    /// address, its kind of login, and its user or key id. The secret
    /// stays empty: what is saved answers, unless something is typed.
    fn chose_source(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.chosen = ix
            .checked_sub(1)
            .and_then(|ix| self.sources.get(ix).copied());
        let Some(server) = self
            .chosen
            .and_then(|id| self.store.read(cx).jumpserver_server(id))
            .cloned()
        else {
            return;
        };
        self.url.update(cx, |input, cx| {
            input.set_value(server.base_url.as_ref(), window, cx)
        });
        match &server.auth {
            JumpServerAuth::Password { username } => {
                self.password_auth = true;
                self.user.update(cx, |input, cx| {
                    input.set_value(username.as_ref(), window, cx)
                });
            }
            JumpServerAuth::AccessKey { id } => {
                self.password_auth = false;
                self.user
                    .update(cx, |input, cx| input.set_value(id.as_ref(), window, cx));
            }
        }
        self.secret.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.set_placeholder(t!("jumpserver.form.secret_saved"), window, cx);
        });
        self.refresh_labels(window, cx);
        cx.notify();
    }

    /// What the form says on this thread: values only, nothing that
    /// blocks. The keychain, when a saved source answers with its saved
    /// secret, is read on the background thread by [`resolve_credentials`].
    fn form_snapshot(&self, cx: &App) -> FormSnapshot {
        let saved = self.chosen.and_then(|id| {
            self.store
                .read(cx)
                .jumpserver_server(id)
                .map(|server| server.secret())
        });
        FormSnapshot {
            base_url: self.url.read(cx).value().trim().to_string(),
            password_auth: self.password_auth,
            user: self.user.read(cx).value().trim().to_string(),
            typed: self.secret.read(cx).value().to_string(),
            saved,
            secrets: self.store.read(cx).secrets(),
        }
    }

    /// The chosen organization, as the org step left it.
    fn chosen_org(&self, cx: &App) -> Option<OrgChoice> {
        let ix = self.org.read(cx).selected_index(cx).map(|ix| ix.row)?;
        self.orgs.get(ix).cloned()
    }

    /// Connect: verify the credentials and list the organizations. One
    /// organization goes straight to reading it; several ask which.
    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = self.form_snapshot(cx);
        self.error = None;
        self.working = Some(Working::Orgs);
        let fetcher = self.fetcher.clone();
        self._reads.push(cx.spawn_in(window, async move |this, cx| {
            let outcome = cx
                .background_spawn(async move {
                    let credentials = resolve_credentials(snapshot)?;
                    Ok::<_, SharedString>(fetcher.orgs(credentials).await)
                })
                .await;
            this.update_in(cx, |this, window, cx| match outcome {
                Err(message) => {
                    this.working = None;
                    this.error = Some(message);
                    cx.notify();
                }
                Ok(orgs) => this.got_orgs(orgs, window, cx),
            })
            .ok();
        }));
        cx.notify();
    }

    fn got_orgs(
        &mut self,
        orgs: Result<Vec<OrgChoice>, FetchError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.working = None;
        match orgs {
            Err(error) => self.error = Some(error.message()),
            Ok(orgs) => {
                self.orgs = orgs.clone();
                if orgs.is_empty() {
                    // The bastion named no organization this account can
                    // see: the session's own serves, read on.
                    self.read_assets(cx);
                } else {
                    let labels: Vec<SharedString> = orgs
                        .iter()
                        .map(|org| SharedString::from(org.name.clone()))
                        .collect();
                    self.org.update(cx, |select, cx| {
                        select.set_items(labels, window, cx);
                        select.set_selected_index(Some(IndexPath::new(0)), window, cx);
                    });
                    if orgs.len() == 1 {
                        // One serves: asking is pointless, and naming it
                        // makes the requests land in it rather than in
                        // whatever organization the session defaults to.
                        self.read_assets(cx);
                    } else {
                        self.step = Step::Orgs;
                    }
                }
            }
        }
        cx.notify();
    }

    /// Read the assets of the chosen organization, telling the progress as
    /// it goes.
    fn read_assets(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.form_snapshot(cx);
        let org = self.chosen_org(cx).map(|org| org.id);
        self.step = Step::Preview;
        self.working = Some(Working::Assets);
        self.progress = None;
        self.error = None;
        let fetcher = self.fetcher.clone();
        let (progress, lines) = async_channel::unbounded::<Reading>();
        // Each line the fetch tells lands in the dialog as it lands; the
        // channel closes when the fetch ends. Lines that arrive together
        // are shown as the last of them, so a big organization does not
        // make a repaint per asset.
        self._reads.push(cx.spawn(async move |this, cx| {
            while let Ok(line) = lines.recv().await {
                let mut latest = line;
                while let Ok(next) = lines.try_recv() {
                    latest = next;
                }
                this.update(cx, |this, cx| {
                    this.progress = Some(latest);
                    cx.notify();
                })
                .ok();
            }
        }));
        self._reads.push(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn(async move {
                    let mut credentials = resolve_credentials(snapshot)?;
                    credentials.org = org;
                    Ok::<_, SharedString>(fetcher.fetch(credentials, progress).await)
                })
                .await;
            this.update(cx, |this, cx| match outcome {
                Err(message) => {
                    this.working = None;
                    this.progress = None;
                    this.step = Step::Form;
                    this.error = Some(message);
                    cx.notify();
                }
                Ok(fetched) => this.got_fetch(fetched, cx),
            })
            .ok();
        }));
        cx.notify();
    }

    fn got_fetch(&mut self, fetched: Result<Fetched, FetchError>, cx: &mut Context<Self>) {
        self.working = None;
        self.progress = None;
        match fetched {
            Err(error) => {
                self.step = Step::Form;
                self.error = Some(error.message());
            }
            Ok(read) => {
                self.groups = read
                    .nodes
                    .iter()
                    .map(|node| (node.id.clone(), node.path.clone()))
                    .collect();
                self.rows = preview_rows(&read, self.store.read(cx), self.server_for_rows(cx));
                self.editors.clear();
                self.step = Step::Preview;
                // Some details could not be read: say so, since those
                // assets are not in the list to import.
                if read.failed > 0 {
                    self.error = Some(t!(
                        "jumpserver.preview.partial",
                        count = read.failed.to_string()
                    ));
                }
            }
        }
        cx.notify();
    }

    /// The source the preview's 已导入 rows are told against: the one
    /// picked, or a saved one the form's address and organization name the
    /// same.
    fn server_for_rows(&self, cx: &App) -> Option<JumpServerServerId> {
        if let Some(id) = self.chosen {
            return Some(id);
        }
        let base_url = self.url.read(cx).value().trim().to_string();
        let org = self.chosen_org(cx);
        let draft = source_draft(&base_url, org.as_ref());
        self.store
            .read(cx)
            .jumpserver_servers()
            .iter()
            .find(|server| server.draft().is_same(&draft))
            .map(|server| server.id)
    }

    /// How many hosts the commit button would import.
    fn import_count(&self) -> usize {
        self.rows.iter().filter(|row| row.will_import()).count()
    }

    fn set_all_selected(&mut self, selected: bool, cx: &mut Context<Self>) {
        for row in self.rows.iter_mut().filter(|row| !row.existing) {
            row.selected = selected;
        }
        cx.notify();
    }

    /// Check the rows and write them: the source, its secret, then every
    /// host in one transaction. `false` keeps the dialog open.
    fn commit(
        &mut self,
        on_imported: &ImportHandler,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.import_count() == 0 {
            return false;
        }
        let base_url = self.url.read(cx).value().trim().to_string();
        if base_url.is_empty() {
            self.error = Some(t!("jumpserver.form.no_url"));
            cx.notify();
            return false;
        }
        let typed = self.secret.read(cx).value().to_string();
        let typed = (!typed.is_empty()).then_some(typed);
        let org = self.chosen_org(cx);
        let rows: Vec<&Row> = self.rows.iter().filter(|row| row.will_import()).collect();
        // The drafts, checked before anything is written: a row whose
        // group cannot be made or whose draft is broken says so and stops
        // the import, as an import of files does. The source they are
        // entered through is named after that check: it comes second, so
        // nothing is left behind when a row does not pass.
        for row in &rows {
            let group = self.group_of(row);
            if let Err(error) = self.store.read(cx).resolve_group_path(&group) {
                use crate::host::GroupPathError;
                let message = match error {
                    GroupPathError::EmptyLevel { path } => t!(
                        "host.import.error.group_empty_level",
                        name = row.name.as_str(),
                        path = path
                    ),
                    GroupPathError::Ambiguous { count, path } => t!(
                        "host.import.error.group_ambiguous",
                        name = row.name.as_str(),
                        count = count,
                        path = path
                    ),
                };
                window.push_notification(form_error_notification(message), cx);
                return false;
            }
            if let Err(error) = host_draft(row, JumpServerServerId(0)).0.validated() {
                window.push_notification(form_error_notification(error.message()), cx);
                return false;
            }
        }
        // The source: the one picked, updated with the form; or a saved
        // one the form names the same, kept; or a new one.
        let server_id = match self.chosen {
            Some(id) => {
                let mut draft = self
                    .store
                    .read(cx)
                    .jumpserver_server(id)
                    .map(|saved| saved.draft())
                    .unwrap_or_else(|| source_draft(&base_url, org.as_ref()));
                draft.base_url = base_url.clone().into();
                self.store.update(cx, |store, cx| {
                    store.update_jumpserver_server(id, draft, cx)
                });
                id
            }
            None => {
                let mut draft = source_draft(&base_url, org.as_ref());
                draft.auth = form_auth(self, cx);
                self.store.update(cx, |store, cx| {
                    match store
                        .jumpserver_servers()
                        .iter()
                        .find(|saved| saved.draft().is_same(&draft))
                        .map(|saved| saved.id)
                    {
                        Some(id) => id,
                        None => store.insert_jumpserver_server(draft, cx),
                    }
                })
            }
        };
        if let Some(secret) = typed {
            let secret_ref = self
                .store
                .read(cx)
                .jumpserver_server(server_id)
                .map(|saved| saved.secret());
            if let Some(secret_ref) = secret_ref {
                self.store.update(cx, |store, cx| {
                    store.save_secret(secret_ref, Some(secret), cx)
                });
            }
        }
        let drafts: Vec<(HostDraft, String, Option<HostOs>)> =
            rows.iter().map(|row| host_draft(row, server_id)).collect();
        // Every host of the import, in one go.
        let (_, failures) = self.store.update(cx, |store, cx| {
            store.capture_failures(cx, |store, cx| {
                store.in_one_transaction(cx, |store, cx| {
                    for (draft, group, os) in &drafts {
                        let plan = store
                            .resolve_group_path(group)
                            .ok()
                            .and_then(|plan| store.place_group(plan, cx));
                        let mut draft = draft.clone();
                        draft.group = plan;
                        if let Ok(draft) = draft.validated() {
                            let id = store.insert(draft, cx);
                            if let Some(os) = os {
                                store.set_host_os(id, Some(*os), cx);
                            }
                        }
                    }
                })
            })
        });
        let outcome = ImportOutcome {
            hosts: drafts.len(),
            failed: !failures.is_empty(),
        };
        on_imported(outcome, window, cx);
        true
    }

    /// The group path a row lands in: its node's, `Default/Prod/DB`.
    fn group_of(&self, row: &Row) -> String {
        row.asset
            .nodes
            .first()
            .and_then(|node| self.groups.get(node))
            .cloned()
            .unwrap_or_default()
    }

    fn make_editors(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(ix) else {
            return;
        };
        if row.existing || self.editors.contains_key(&ix) {
            return;
        }
        let (name, group) = (row.name.clone(), self.group_of(row));
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(row.asset.address.clone())
                .default_value(name)
        });
        let group = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("jumpserver.preview.group_placeholder"))
                .default_value(group)
        });
        let subscriptions = [
            self.watch(&name, ix, |row, value| row.name = value, cx),
            self.watch(&group, ix, |row, value| row.group = value, cx),
        ];
        self.editors.insert(
            ix,
            RowEditors {
                name,
                group,
                _subscriptions: subscriptions,
            },
        );
    }

    /// Write an input's text into its row as it is typed, and keep the row
    /// in view when Tab reaches it.
    fn watch(
        &self,
        input: &Entity<InputState>,
        ix: usize,
        write: fn(&mut Row, String),
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe(
            input,
            move |this, input, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    let value = input.read(cx).value().to_string();
                    if let Some(row) = this.rows.get_mut(ix) {
                        write(row, value);
                    }
                    cx.notify();
                }
                InputEvent::Focus => this.scroll.scroll_to_item(ix, ScrollStrategy::Nearest),
                _ => {}
            },
        )
    }

    fn render_form(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.working.is_some();
        let fixed = busy || self.chosen.is_some();
        let plain = |state: &Entity<InputState>, id: &'static str, disabled: bool| {
            Input::new(state).id(id).small().disabled(disabled)
        };
        let secret = |this: &Self, id: &'static str| {
            Input::new(&this.secret)
                .id(id)
                .small()
                .mask_toggle()
                .content_type(InputContentType::Password)
                .disabled(this.working.is_some())
        };
        let note = match self.password_auth {
            true => t!("jumpserver.form.note_password"),
            false => t!("jumpserver.form.note_key"),
        };
        Form::new()
            .child(
                Field::new().label(t!("jumpserver.form.source")).child(
                    div()
                        .id("jms-source")
                        .test_support()
                        .w_full()
                        .child(Select::new(&self.source).small().disabled(busy)),
                ),
            )
            .child(
                Field::new()
                    .label(t!("jumpserver.form.url"))
                    .required(true)
                    .child(plain(&self.url, "jms-url", busy)),
            )
            .child(
                Field::new().label(t!("jumpserver.form.auth")).child(
                    div()
                        .id("jms-auth")
                        .test_support()
                        .w_full()
                        .child(Select::new(&self.auth).small().disabled(fixed)),
                ),
            )
            .child(
                Field::new()
                    .label(match self.password_auth {
                        true => t!("jumpserver.form.user"),
                        false => t!("jumpserver.form.key_id"),
                    })
                    .required(true)
                    .child(match self.password_auth {
                        true => plain(&self.user, "jms-user", fixed),
                        false => plain(&self.user, "jms-key-id", fixed),
                    }),
            )
            .child(
                Field::new()
                    .label(t!("jumpserver.form.secret"))
                    .required(self.chosen.is_none())
                    .child(match self.password_auth {
                        true => secret(self, "jms-password"),
                        false => secret(self, "jms-key-secret"),
                    }),
            )
            .child(
                Field::new().child(
                    div()
                        .id("jms-form-note")
                        .test_support()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(note),
                ),
            )
    }

    /// What stands where the rows will be, while they are read.
    fn render_progress(&self, cx: &App) -> impl IntoElement {
        let text = match (&self.progress, self.working) {
            (Some(Reading::Details { done, total }), _) => t!(
                "jumpserver.preview.counting",
                progress = format!("{done} / {total}")
            ),
            (Some(Reading::List), _) => t!("jumpserver.preview.reading_list"),
            _ => t!("jumpserver.preview.loading"),
        };
        h_flex()
            .id("jms-progress")
            .test_support()
            .gap_2()
            .justify_center()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(Spinner::new().small())
            .child(text)
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let selectable = self.rows.iter().filter(|row| !row.existing).count();
        let all = selectable > 0 && self.import_count() == selectable;
        let theme = cx.theme();
        row_frame(
            h_flex()
                .id("jms-header")
                .h(rems(2.25))
                .border_b_1()
                .border_color(theme.border)
                .text_xs()
                .text_color(theme.muted_foreground),
            Checkbox::new("jms-select-all")
                .small()
                .checked(all)
                .disabled(selectable == 0)
                .accessibility_label(t!("jumpserver.preview.select_all"))
                .on_click(cx.listener(move |this, _: &bool, _, cx| this.set_all_selected(!all, cx)))
                .into_any_element(),
            [
                t!("jumpserver.preview.column.name"),
                t!("jumpserver.preview.column.group"),
                t!("jumpserver.preview.column.address"),
                t!("jumpserver.preview.column.port"),
                t!("jumpserver.preview.column.account"),
                t!("jumpserver.preview.column.status"),
            ]
            .map(|label| div().truncate().child(label).into_any_element()),
        )
    }

    fn render_row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let row = &self.rows[ix];
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let editors = self.editors.get(&ix).filter(|_| !row.existing);
        let text = |id: &'static str, value: String| {
            let full = value.clone();
            div()
                .id((id, ix))
                .test_support()
                .aria_label(value.clone())
                .truncate()
                .text_color(muted)
                .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                .child(value)
                .into_any_element()
        };
        let name = match editors {
            Some(editors) => Input::new(&editors.name)
                .id(("jms-name", ix))
                .small()
                .into_any_element(),
            None => text("jms-name", row.name.clone()),
        };
        let group = match editors {
            Some(editors) => Input::new(&editors.group)
                .id(("jms-group", ix))
                .small()
                .into_any_element(),
            None => text("jms-group", row.group.clone()),
        };
        let account = if row.account.username.is_empty() {
            row.account.alias.clone()
        } else {
            row.account.username.clone()
        };
        let account = div()
            .id(("jms-account", ix))
            .test_support()
            .aria_label(account.clone())
            .truncate()
            .text_color(muted)
            .child(account)
            .into_any_element();
        let status = if row.existing {
            t!("jumpserver.preview.existing")
        } else {
            t!("jumpserver.preview.new")
        };
        let status = div()
            .id(("jms-status", ix))
            .test_support()
            .aria_label(status.clone())
            .when(row.existing, |status| status.text_color(muted))
            .child(status)
            .into_any_element();
        let address = div()
            .id(("jms-address", ix))
            .test_support()
            .aria_label(row.asset.address.clone())
            .min_w_0()
            .truncate()
            .font_family(theme.mono_font_family.clone())
            .when(row.existing, |address| address.text_color(muted))
            .child(row.asset.address.clone())
            .into_any_element();
        let port = div()
            .id(("jms-port", ix))
            .font_family(theme.mono_font_family.clone())
            .when(row.existing, |port| port.text_color(muted))
            .child(row.asset.ssh_port.unwrap_or(22).to_string())
            .into_any_element();
        let checkbox = Checkbox::new(("jms-select", ix))
            .small()
            .checked(row.will_import())
            .disabled(row.existing)
            .accessibility_label(row.name.clone())
            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                if let Some(row) = this.rows.get_mut(ix) {
                    row.selected = *checked;
                }
                cx.notify();
            }))
            .into_any_element();
        // `test_support()` would wrap the frame in an `Observed`; the cells
        // carry the ids a test finds the row by.
        row_frame(
            h_flex()
                .id(("jms-row", ix))
                .h(rems(ROW_HEIGHT))
                .border_b_1()
                .border_color(theme.border)
                .text_sm(),
            checkbox,
            [name, group, address, port, account, status],
        )
        .into_any_element()
    }

    /// The table's box: the header over the rows, or over what stands in
    /// for them while they are read. Its height does not change, so the
    /// dialog does not jump.
    fn render_table(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rem = window.rem_size();
        let height = (window.viewport_size().height * 0.45)
            .max(rems(10.).to_pixels(rem))
            .min(rems(26.).to_pixels(rem));
        let reading = self.working == Some(Working::Assets);
        let theme = cx.theme();
        let body = div()
            .id("jms-rows")
            .test_support()
            .relative()
            .flex_1()
            .min_h_0()
            .map(|body| {
                if reading || self.rows.is_empty() {
                    body.child(self.render_progress(cx))
                } else {
                    body.child(
                        uniform_list(
                            "jms-list",
                            self.rows.len(),
                            cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                                range
                                    .map(|ix| {
                                        this.make_editors(ix, window, cx);
                                        this.render_row(ix, cx)
                                    })
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .size_full()
                        .track_scroll(&self.scroll),
                    )
                }
            })
            .vertical_scrollbar(&self.scroll);
        v_flex()
            .h(height)
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius)
            .overflow_hidden()
            .child(self.render_header(cx))
            .child(body)
    }

    fn render_error(&self, cx: &App) -> Option<impl IntoElement> {
        self.error.as_ref().map(|error| {
            div()
                .id("jms-error")
                .test_support()
                .aria_label(error.clone())
                .text_sm()
                .text_color(cx.theme().danger)
                .child(error.clone())
        })
    }
}

impl Render for JumpServerDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let note = t!("jumpserver.note");
        v_flex()
            .id("jumpserver-dialog")
            .w_full()
            .gap_3()
            .child(
                div()
                    .id("jms-note-top")
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(note),
            )
            .children(self.render_error(cx))
            .map(|view| match self.step {
                Step::Form => view.child(self.render_form(cx)),
                Step::Orgs => view.child(
                    Form::new().child(
                        Field::new().label(t!("jumpserver.org.label")).child(
                            div()
                                .id("jms-org")
                                .test_support()
                                .w_full()
                                .child(Select::new(&self.org).small()),
                        ),
                    ),
                ),
                Step::Preview => view.child(self.render_table(window, cx)),
            })
    }
}

/// The columns, the same for the header and every row: the checkbox, then
/// 名称, 分组, 地址, 端口, 账号, 状态.
fn row_frame(frame: Stateful<Div>, checkbox: AnyElement, cells: [AnyElement; 6]) -> Stateful<Div> {
    let [name, group, address, port, account, status] = cells;
    let cell = |width: Option<f32>, child: AnyElement| {
        div()
            .h_full()
            .flex()
            .items_center()
            .min_w_0()
            .map(|cell| match width {
                Some(width) => cell.w(rems(width)).flex_shrink_0(),
                None => cell.flex_1(),
            })
            .child(child)
    };
    frame
        .w_full()
        .px_2()
        .gap_2()
        .child(cell(Some(1.25), checkbox))
        .child(cell(None, name))
        .child(cell(None, group))
        .child(cell(None, address))
        .child(cell(Some(3.5), port))
        .child(cell(Some(9.), account))
        .child(cell(Some(4.5), status))
}

/// The source a form names: one bastion at the organization `org`, named
/// after its host and organization. The authentication is the caller's to
/// fill in.
fn source_draft(base_url: &str, org: Option<&OrgChoice>) -> JumpServerServerDraft {
    let host = url::Url::parse(base_url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
        .unwrap_or_default();
    let name = match org {
        Some(org) => format!("{host} · {}", org.name),
        None => host,
    };
    JumpServerServerDraft {
        name: name.into(),
        base_url: base_url.trim().to_string().into(),
        org: org.map(|org| org.id.clone().into()),
        org_name: org.map(|org| org.name.clone().into()),
        auth: JumpServerAuth::Password {
            username: String::new().into(),
        },
        ssh_port: 2222,
    }
}

/// How the form says to call the bastion.
fn form_auth(dialog: &JumpServerDialog, cx: &App) -> JumpServerAuth {
    let user = dialog.user.read(cx).value().trim().to_string();
    match dialog.password_auth {
        true => JumpServerAuth::Password {
            username: user.into(),
        },
        false => JumpServerAuth::AccessKey { id: user.into() },
    }
}

/// The form's values as the background thread takes them: the keychain
/// handle rather than a read, since reading one blocks.
struct FormSnapshot {
    base_url: String,
    password_auth: bool,
    user: String,
    typed: String,
    /// The saved source's secret entry, when a saved source is picked and
    /// no secret was typed.
    saved: Option<crate::secrets::SecretRef>,
    secrets: crate::secrets::SharedSecretStore,
}

/// The credentials the form describes, with the keychain read here on the
/// background thread: the typed secret first, the saved one otherwise.
fn resolve_credentials(snapshot: FormSnapshot) -> Result<Credentials, SharedString> {
    if snapshot.base_url.is_empty() {
        return Err(t!("jumpserver.form.no_url"));
    }
    let secret = match (snapshot.typed.is_empty(), snapshot.saved) {
        (false, _) => Some(Zeroizing::new(snapshot.typed)),
        (true, Some(saved)) => snapshot
            .secrets
            .get(&saved)
            .map_err(|error| secret_error(&error))?
            .filter(|secret| !secret.is_empty()),
        (true, None) => None,
    };
    let auth = match snapshot.password_auth {
        true => {
            if snapshot.user.is_empty() {
                return Err(t!("jumpserver.form.no_user"));
            }
            let password = secret.ok_or_else(|| t!("jumpserver.form.no_secret"))?;
            Auth::Password {
                username: snapshot.user,
                password,
            }
        }
        false => {
            if snapshot.user.is_empty() {
                return Err(t!("jumpserver.form.no_key_id"));
            }
            let secret = secret.ok_or_else(|| t!("jumpserver.form.no_secret"))?;
            Auth::AccessKey {
                id: snapshot.user,
                secret,
            }
        }
    };
    Ok(Credentials {
        base_url: snapshot.base_url,
        org: None,
        auth,
    })
}

/// The rows a read gives: every asset at every account, in group order,
/// the first account of each selected and the rest left for the user to
/// pick, and the ones of the source already saved marked.
fn preview_rows(read: &Fetched, store: &HostStore, server: Option<JumpServerServerId>) -> Vec<Row> {
    let groups: HashMap<String, String> = read
        .nodes
        .iter()
        .map(|node| (node.id.clone(), node.path.clone()))
        .collect();
    let mut rows = Vec::new();
    for asset in &read.assets {
        let group = asset
            .nodes
            .first()
            .and_then(|node| groups.get(node))
            .cloned()
            .unwrap_or_default();
        for (ix, account) in asset.accounts.iter().enumerate() {
            rows.push(Row {
                asset: asset.clone(),
                account: account.clone(),
                selected: ix == 0,
                name: row_name(asset, account, asset.accounts.len() > 1),
                group: group.clone(),
                existing: false,
            });
        }
    }
    rows.sort_by(|a, b| (&a.group, &a.name).cmp(&(&b.group, &b.name)));
    if let Some(server) = server {
        let saved: Vec<(u64, &str, &str)> = store
            .hosts()
            .iter()
            .filter_map(|host| match &host.route {
                Route::JumpServer(jump) => {
                    Some((jump.server.0, jump.asset.as_ref(), jump.account.as_ref()))
                }
                _ => None,
            })
            .collect();
        for row in &mut rows {
            // A host imported by an earlier version may hold the account's
            // id where this one holds its alias (or the other way round),
            // so both spellings count as the same account.
            row.existing = saved.contains(&(
                server.0,
                row.asset.asset_id.as_str(),
                row.account.alias.as_str(),
            )) || saved.contains(&(
                server.0,
                row.asset.asset_id.as_str(),
                row.account.id.as_str(),
            ));
            if row.existing {
                row.selected = false;
            }
        }
    }
    rows
}

/// A row's name: the asset's, with the account in brackets when the asset
/// has several, so two rows of one asset do not look alike.
fn row_name(asset: &AssetRow, account: &AccountRow, several: bool) -> String {
    match several && !account.username.is_empty() {
        true => t!(
            "jumpserver.preview.name_with_account",
            name = asset.name.as_str(),
            account = account.username.as_str()
        )
        .to_string(),
        false => asset.name.clone(),
    }
}

/// The host a row adds: at the asset's own address and port, for show and
/// for the tree, entered through the bastion, its shell alone (a bastion
/// serves one channel per connection). The platform the bastion named is
/// the mark the tree shows: a host behind one is not probed.
fn host_draft(row: &Row, server: JumpServerServerId) -> (HostDraft, String, Option<HostOs>) {
    let mut draft = HostDraft::new(
        row.name.trim().to_string(),
        row.asset.address.clone(),
        row.asset.ssh_port.unwrap_or(22),
        row.account.username.trim().to_string(),
        AuthKind::NoPassword,
        None,
    )
    .with_route(Route::JumpServer(JumpServerRoute::new(
        server,
        row.asset.asset_id.clone(),
        row.account.alias.clone(),
    )));
    draft.shell_only = true;
    let os = row.asset.platform.as_deref().and_then(host_os_of_platform);
    (draft, row.group.clone(), os)
}

/// A saved source's label in the 源 field: its name, with the
/// organization when it names one.
fn source_label(name: &str, org: Option<&str>) -> String {
    match org {
        Some(org) => format!("{name} · {org}"),
        None => name.to_string(),
    }
}

/// Open the wizard, reading through `fetcher`. Once the user imports, the
/// outcome goes to `on_imported`, and focus goes back to `return_focus`.
pub fn open_jumpserver_import_dialog(
    store: Entity<HostStore>,
    fetcher: Arc<dyn JumpServerFetch>,
    on_imported: ImportHandler,
    return_focus: FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| JumpServerDialog::new(store, fetcher, window, cx));
    window.open_dialog(cx, move |dialog, window, cx| {
        let count = view.read(cx).import_count();
        let viewport = window.viewport_size();
        let return_focus = return_focus.clone();
        let on_imported = on_imported.clone();
        let step = view.read(cx).step;
        let dialog = dialog
            .title(t!("jumpserver.title"))
            .w(rems(72.)
                .to_pixels(window.rem_size())
                .min(viewport.width * 0.94))
            .margin_top(viewport.height * 0.05)
            .max_h(viewport.height * 0.9)
            .overlay_closable(false)
            .child(view.clone());
        let busy = view.read(cx).working.is_some();
        let connect = {
            let view = view.clone();
            Button::new("jms-connect")
                .label(t!("jumpserver.form.connect"))
                .small()
                .loading(busy)
                .disabled(busy)
                .on_click(move |_, window, cx| view.update(cx, |view, cx| view.connect(window, cx)))
        };
        let cancel = DialogClose::new().trigger(|button| button.label(t!("common.cancel")));
        let footer = match step {
            Step::Form | Step::Preview => DialogFooter::new()
                .w_full()
                .justify_between()
                .child(connect)
                .child(
                    h_flex()
                        .gap_2()
                        .child(cancel)
                        .when(step == Step::Preview, |side| {
                            side.child(
                                DialogAction::new().child(
                                    Button::new("commit")
                                        .primary()
                                        .label(tn!("jumpserver.import.commit", count))
                                        .disabled(count == 0),
                                ),
                            )
                        }),
                ),
            Step::Orgs => DialogFooter::new()
                .w_full()
                .justify_between()
                .child(connect)
                .child(
                    h_flex()
                        .gap_2()
                        .child(cancel)
                        .child(DialogAction::new().child({
                            let view = view.clone();
                            Button::new("jms-next")
                                .primary()
                                .label(t!("jumpserver.org.next"))
                                .on_click(move |_, _window, cx| {
                                    view.update(cx, |view, cx| view.read_assets(cx))
                                })
                        })),
                ),
        };
        let view_commit = view.clone();
        dialog
            .footer(footer)
            .on_ok(move |_, window, cx| {
                view_commit.update(cx, |view, cx| view.commit(&on_imported, window, cx))
            })
            .on_close(move |_, window, cx| {
                dismiss_form_error(window, cx);
                return_focus.focus(window, cx);
            })
    });
}
