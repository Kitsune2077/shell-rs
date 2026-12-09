//! What the wizard reads from a bastion host: one fetcher interface, the
//! real one over the JumpServer API, and whatever a test hands the dialog
//! instead. The dialog never talks HTTP itself, and the secrets pass
//! through it in one piece, already resolved from the form or the
//! keychain.

use std::time::Duration;

use async_channel::Sender;
use futures::future::{BoxFuture, FutureExt as _};
use shellrs_jumpserver::{Asset, Org};
use zeroize::Zeroizing;

use super::describe::FetchError;

/// How many asset details are read at once. Each is a request of its own
/// to a bastion that may be far away or slow, so a few are kept in the
/// air; not so many that a small server is asked to do more than it can.
const DETAILS_AT_ONCE: usize = 8;

/// The node tree only names the groups: it is given this long beside the
/// details, and the read carries on without it.
const NODES_BUDGET: Duration = Duration::from_secs(30);

/// Run `future` on a runtime of its own, on the calling thread: the
/// wizard runs on the app's background executor, which is not Tokio, and
/// the JumpServer client's HTTP calls need one. It is the same shape as
/// the SSH core's workers, which block a worker thread on a runtime for
/// their whole job; a read blocks one background worker at a time.
fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a tokio runtime")
        .block_on(future)
}

/// Who to call, and as whom. The secret is in here in one piece: the
/// dialog resolved it from what was typed or from the keychain before any
/// of this ran, and it is zeroized when these are dropped.
#[derive(Clone)]
pub struct Credentials {
    pub base_url: String,
    pub org: Option<String>,
    pub auth: Auth,
}

/// Never the secrets themselves.
impl std::fmt::Debug for Credentials {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Credentials")
            .field("base_url", &self.base_url)
            .field("org", &self.org)
            .finish_non_exhaustive()
    }
}

/// How the API call authenticates.
#[derive(Clone)]
pub enum Auth {
    Password {
        username: String,
        password: Zeroizing<String>,
    },
    AccessKey {
        id: String,
        secret: Zeroizing<String>,
    },
}

/// One organization the account belongs to, as the org step offers them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrgChoice {
    pub id: String,
    pub name: String,
}

impl From<&Org> for OrgChoice {
    fn from(org: &Org) -> Self {
        Self {
            id: org.id.clone(),
            name: if org.name.trim().is_empty() {
                org.id.clone()
            } else {
                org.name.clone()
            },
        }
    }
}

/// An asset the user may connect to, with the accounts to enter it by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetRow {
    pub asset_id: String,
    pub name: String,
    pub address: String,
    pub ssh_port: Option<u16>,
    /// The platform's name at the bastion (`Linux`, `CentOS`, `Windows`),
    /// for the mark in the host tree.
    pub platform: Option<String>,
    /// The ids of the nodes the asset sits in, for its group.
    pub nodes: Vec<String>,
    pub accounts: Vec<AccountRow>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountRow {
    /// The account's id at the bastion.
    pub id: String,
    /// What a connection token names it by: the bastion's alias for the
    /// account, which is its id on JumpServer 5 and its username on 3.
    /// The imported host keeps this, because it is what a connection
    /// sends.
    pub alias: String,
    pub username: String,
}

/// One asset-tree node the read found: its id at the bastion and the
/// group path it stands for, `生产/华东`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrgNode {
    pub id: String,
    pub path: String,
}

/// How far one read has come, for the dialog's loading page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    /// The asset list itself is being read.
    List,
    /// `done` of `total` assets have had their detail (port, accounts)
    /// read.
    Details { done: usize, total: usize },
}

/// Everything one organization gave: its nodes, for the groups, and its
/// assets with their accounts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fetched {
    pub nodes: Vec<OrgNode>,
    pub assets: Vec<AssetRow>,
    /// Assets whose detail could not be read: they are not in `assets`,
    /// and the dialog says so rather than quietly offering fewer hosts.
    pub failed: usize,
}

/// The asset's SSH port: the `ssh` protocol's own, or SSH's usual one
/// when no protocol named a port.
fn ssh_port(detail_ssh_port: Option<u16>) -> Option<u16> {
    detail_ssh_port.or(Some(22)).filter(|port| *port != 0)
}

/// Reads what a bastion host offers. One per wizard run; the dialog drops
/// it with the dialog, so a cancelled read goes with it. Boxed futures:
/// the dialog holds it as `Arc<dyn JumpServerFetch>`, behind the seam.
pub trait JumpServerFetch: Send + Sync + 'static {
    /// The organizations the account belongs to. A failed verification is
    /// a failed call: the first thing every fetch does is verify.
    fn orgs(
        &self,
        credentials: Credentials,
    ) -> BoxFuture<'static, Result<Vec<OrgChoice>, FetchError>>;

    /// The nodes and assets of the credentials' organization. Progress
    /// goes to `progress` as it happens; the channel closing never fails
    /// the fetch.
    fn fetch(
        &self,
        credentials: Credentials,
        progress: Sender<Reading>,
    ) -> BoxFuture<'static, Result<Fetched, FetchError>>;
}

/// The real fetcher: the JumpServer API, with the app's name on it.
pub struct ApiFetch;

impl JumpServerFetch for ApiFetch {
    fn orgs(
        &self,
        credentials: Credentials,
    ) -> BoxFuture<'static, Result<Vec<OrgChoice>, FetchError>> {
        async move {
            let client = client(&credentials)?;
            let orgs = match block_on(async { client.orgs().await }) {
                Ok(orgs) => orgs,
                // Listing organizations takes an RBAC permission the
                // account may lack; its own organization (the server's
                // current one) still serves, and the wizard simply does
                // not ask.
                Err(shellrs_jumpserver::Error::PermissionDenied { .. }) => Vec::new(),
                Err(error) => return Err(super::describe::api_error(error)),
            };
            Ok(orgs.iter().map(OrgChoice::from).collect())
        }
        .boxed()
    }

    fn fetch(
        &self,
        credentials: Credentials,
        progress: Sender<Reading>,
    ) -> BoxFuture<'static, Result<Fetched, FetchError>> {
        async move {
            let client = client(&credentials)?;
            block_on(async move {
                use futures::StreamExt as _;
                let _ = progress.try_send(Reading::List);
                let assets = client.assets().await.map_err(super::describe::api_error)?;
                let total = assets.len();
                let _ = progress.try_send(Reading::Details { done: 0, total });
                // The node tree only names the groups; older servers
                // rebuild it slowly, so it reads alongside the details and
                // anything but an answer costs only the suggested group
                // paths, never the import.
                let nodes = async {
                    match tokio::time::timeout(NODES_BUDGET, client.nodes()).await {
                        Ok(Ok(nodes)) => nodes
                            .into_iter()
                            .map(|node| OrgNode {
                                path: node.path(),
                                id: node.id,
                            })
                            .collect::<Vec<OrgNode>>(),
                        _ => Vec::new(),
                    }
                };
                // The list names no ports and no accounts: each asset's
                // detail does. A few at a time, and each one that lands
                // told as it did.
                let done = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
                let details = futures::stream::iter(assets.into_iter().map(|asset| {
                    let client = &client;
                    let progress = progress.clone();
                    let done = done.clone();
                    async move {
                        let detail = client
                            .asset_detail(&asset.id)
                            .await
                            .map_err(super::describe::api_error);
                        let finished = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                        let _ = progress.try_send(Reading::Details {
                            done: finished,
                            total,
                        });
                        (asset, detail)
                    }
                }))
                .buffer_unordered(DETAILS_AT_ONCE)
                .collect::<Vec<_>>();
                let (nodes, details) = futures::join!(nodes, details);
                let mut rows = Vec::new();
                let mut failed = 0usize;
                let mut first_error: Option<FetchError> = None;
                for (asset, detail) in details {
                    match detail {
                        Ok(detail) => rows.push(asset_row(&asset, &detail)),
                        Err(error) => {
                            failed += 1;
                            first_error.get_or_insert(error);
                        }
                    }
                }
                if rows.is_empty() {
                    // No row at all: say why, rather than open an empty
                    // preview.
                    if let Some(error) = first_error {
                        return Err(error);
                    }
                }
                Ok(Fetched {
                    nodes,
                    assets: rows,
                    failed,
                })
            })
        }
        .boxed()
    }
}

fn client(credentials: &Credentials) -> Result<shellrs_jumpserver::JumpServerClient, FetchError> {
    let mut client = shellrs_jumpserver::JumpServerClient::new(&credentials.base_url, "ShellRS")
        .map_err(|_| FetchError::BadAddress)?;
    client.set_org(credentials.org.clone());
    client.set_auth(match &credentials.auth {
        Auth::Password { username, password } => shellrs_jumpserver::Auth::Password {
            username: username.clone(),
            password: password.clone(),
        },
        Auth::AccessKey { id, secret } => shellrs_jumpserver::Auth::AccessKey {
            id: id.clone(),
            secret: secret.clone(),
        },
    });
    Ok(client)
}

/// The importable row of one asset: its SSH assets only, with the
/// accounts the user may enter it by. An asset with no account is still
/// listed: it can be entered with the bastion's own `@USER`.
fn asset_row(asset: &Asset, detail: &shellrs_jumpserver::AssetDetail) -> AssetRow {
    let mut accounts: Vec<AccountRow> = detail
        .accounts
        .iter()
        .map(|account| AccountRow {
            id: account.id.clone(),
            alias: account.token_name().to_string(),
            username: if account.username.trim().is_empty() {
                account.name.clone()
            } else {
                account.username.clone()
            },
        })
        .collect();
    if accounts.is_empty() {
        accounts.push(AccountRow {
            id: "@USER".into(),
            alias: "@USER".into(),
            username: String::new(),
        });
    }
    AssetRow {
        asset_id: asset.id.clone(),
        name: if asset.name.trim().is_empty() {
            asset.address.clone()
        } else {
            asset.name.clone()
        },
        address: asset.address.clone(),
        ssh_port: ssh_port(detail.ssh_port()),
        platform: asset
            .platform
            .as_ref()
            .map(|platform| platform.name.clone()),
        nodes: asset
            .nodes
            .iter()
            .map(|node| node.id().to_string())
            .collect(),
        accounts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_asset_without_accounts_is_entered_with_the_bastions_own() {
        let asset = Asset {
            id: "a1".into(),
            name: String::new(),
            address: "10.0.0.9".into(),
            platform: None,
            nodes: Vec::new(),
            is_active: true,
        };
        let detail = shellrs_jumpserver::AssetDetail {
            protocols: Vec::new(),
            accounts: Vec::new(),
        };
        let row = asset_row(&asset, &detail);
        assert_eq!(row.accounts.len(), 1);
        assert_eq!(row.accounts[0].alias, "@USER");
        assert_eq!(row.name, "10.0.0.9", "an unnamed asset is its address");
        assert_eq!(
            row.ssh_port,
            Some(22),
            "no protocol named: SSH's usual port"
        );
    }

    #[test]
    fn an_account_keeps_the_name_a_connection_token_takes() {
        // JumpServer 3 aliases an account by its username, 5 by its id:
        // the row keeps both, and the alias is what a token names.
        let asset = Asset {
            id: "a1".into(),
            name: "web-01".into(),
            address: "10.0.0.9".into(),
            platform: None,
            nodes: Vec::new(),
            is_active: true,
        };
        let detail = shellrs_jumpserver::AssetDetail {
            protocols: Vec::new(),
            accounts: vec![shellrs_jumpserver::Account {
                id: "acc-1".into(),
                name: "root".into(),
                username: "root".into(),
                alias: "root".into(),
                secret_type: None,
            }],
        };
        let row = asset_row(&asset, &detail);
        assert_eq!(row.accounts[0].id, "acc-1");
        assert_eq!(row.accounts[0].alias, "root");
        assert_eq!(row.accounts[0].username, "root");
    }
}
