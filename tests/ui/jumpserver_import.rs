//! 从 JumpServer 导入: the wizard reads a bastion host (through a fake
//! here, as the SFTP tabs read fake filesystems), picks the organization
//! and the assets, and adds them as hosts entered through it.

use shellrs::app::ImportJumpServer;
use shellrs::host::{AuthKind, HostData, JumpServerAuth, JumpServerRoute, Route};
use shellrs::jumpserver::{
    AccountRow, AssetRow, Credentials, FetchError, Fetched, JumpServerFetch, OrgChoice, OrgNode,
    Reading,
};
use shellrs::secrets::InMemorySecretStore;

use crate::support::*;

/// A bastion the test stands in for: two organizations, one node, and two
/// assets, the first entered with two accounts.
struct FakeBastion;

impl JumpServerFetch for FakeBastion {
    fn orgs(
        &self,
        credentials: Credentials,
    ) -> futures::future::BoxFuture<'static, Result<Vec<OrgChoice>, FetchError>> {
        Box::pin(async move {
            assert_eq!(credentials.base_url, "https://jms.example.com");
            Ok(vec![
                OrgChoice {
                    id: "org-1".into(),
                    name: "默认组织".into(),
                },
                OrgChoice {
                    id: "org-2".into(),
                    name: "生产".into(),
                },
            ])
        })
    }

    fn fetch(
        &self,
        credentials: Credentials,
        _progress: async_channel::Sender<Reading>,
    ) -> futures::future::BoxFuture<'static, Result<Fetched, FetchError>> {
        Box::pin(async move {
            assert_eq!(
                credentials.org.as_deref(),
                Some("org-1"),
                "the first organization is picked"
            );
            Ok(Fetched {
                nodes: vec![OrgNode {
                    id: "node-1".into(),
                    path: "生产/华东".into(),
                }],
                assets: vec![
                    AssetRow {
                        asset_id: "asset-1".into(),
                        name: "web-01".into(),
                        address: "10.0.1.1".into(),
                        ssh_port: Some(22),
                        platform: Some("CentOS 7.9".into()),
                        nodes: vec!["node-1".into()],
                        accounts: vec![
                            AccountRow {
                                id: "acc-root".into(),
                                alias: "acc-root".into(),
                                username: "root".into(),
                            },
                            AccountRow {
                                id: "acc-deploy".into(),
                                alias: "acc-deploy".into(),
                                username: "deploy".into(),
                            },
                        ],
                    },
                    AssetRow {
                        asset_id: "asset-2".into(),
                        name: "db-01".into(),
                        address: "10.0.1.2".into(),
                        ssh_port: Some(2222),
                        platform: Some("Ubuntu".into()),
                        nodes: vec!["node-1".into()],
                        accounts: vec![AccountRow {
                            id: "acc-root".into(),
                            alias: "acc-root".into(),
                            username: "root".into(),
                        }],
                    },
                ],
                failed: 0,
            })
        })
    }
}

/// Open the wizard with the fake bastion reading it.
fn open_wizard(cx: &mut TestAppContext, handle: WindowHandle<Root>, workspace: &Entity<Workspace>) {
    let workspace = workspace.clone();
    in_frame(cx, handle, |window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_jumpserver_import(std::sync::Arc::new(FakeBastion), window, cx)
        });
    });
}

/// Fill the form with the bastion's login.
fn fill_form(cx: &mut TestAppContext, handle: WindowHandle<Root>) {
    in_frame(cx, handle, |window, cx| {
        for (field, text) in [
            ("jms-url", "https://jms.example.com"),
            ("jms-user", "admin"),
            ("jms-password", "the-password"),
        ] {
            window.click(field, cx);
            window.input(text, cx);
        }
    });
}

/// Connect, pick the first organization, read its assets, and wait for
/// the rows.
async fn read_rows(cx: &mut TestAppContext, handle: WindowHandle<Root>) {
    in_frame(cx, handle, |window, cx| window.click("jms-connect", cx));
    cx.wait_for(handle.into(), Duration::from_secs(2), |window, cx| {
        window.render_frame(cx);
        window.try_find("jms-next").is_some()
    })
    .await;
    in_frame(cx, handle, |window, cx| window.click("jms-next", cx));
    cx.wait_for(handle.into(), Duration::from_secs(2), |window, cx| {
        window.render_frame(cx);
        window.try_find(("jms-status", 0usize)).is_some()
    })
    .await;
}

#[gpui_kit::test]
async fn assets_are_imported_as_hosts_entered_through_the_bastion(cx: &mut TestAppContext) {
    let secrets = Arc::new(InMemorySecretStore::default());
    let store = HostStore::empty().with_secrets(secrets.clone());
    let (handle, workspace) = open_workspace_with_store(cx, store);
    open_wizard(cx, handle, &workspace);
    fill_form(cx, handle);
    read_rows(cx, handle).await;

    // Two assets, the first at two accounts: three rows, the first account
    // of each picked and the second left unchecked; the group is the
    // node's path. Sorted by group then name: db-01, web-01（deploy）,
    // web-01（root）.
    in_frame(cx, handle, |window, _| {
        let picked: Vec<_> = (0..3usize)
            .map(|ix| window.find(("jms-select", ix)).checked())
            .collect();
        assert_eq!(picked, [Some(true), Some(false), Some(true)]);
        assert_eq!(window.find("jms-select-all").checked(), Some(false));
        assert_eq!(window.find(("jms-status", 0usize)).label(), Some("新主机"));
        // The group is an editable field: its value is the node's path.
        assert_eq!(
            window.find(("jms-group", 0usize)).value(),
            Some("生产/华东")
        );
    });

    in_frame(cx, handle, |window, cx| window.click("commit", cx));
    cx.run_until_parked();

    workspace.read_with(cx, |workspace, cx| {
        let store = workspace.store().read(cx);
        let hosts = store.hosts();
        // The unchecked account of web-01 is left out; row order is by
        // group then name, so db-01 comes before web-01.
        let names: Vec<&str> = hosts.iter().map(|host| host.name.as_ref()).collect();
        assert!(names.contains(&"db-01"), "{names:?}");
        assert!(names.contains(&"web-01（root）"), "{names:?}");
        assert!(!names.contains(&"web-01（deploy）"), "{names:?}");
        assert_eq!(hosts.len(), 2);
        for host in hosts {
            assert!(
                host.shell_only,
                "a bastion serves one channel per connection"
            );
            let Route::JumpServer(jump) = &host.route else {
                panic!("{:?}", host.route);
            };
            assert_eq!(jump.account, "acc-root");
            match host.name.as_ref() {
                "db-01" => {
                    assert_eq!(jump.asset, "asset-2");
                    assert_eq!(host.port, 2222);
                }
                _ => assert_eq!(jump.asset, "asset-1"),
            }
            // The platform the bastion named is the tree's mark: a host
            // behind one is not probed.
            assert!(host.os.is_some(), "{}", host.name);
            assert_eq!(store.group_path(host.group.unwrap()), "生产 / 华东");
        }
        // The source and its secret: one, under the typed password.
        let [server] = store.jumpserver_servers() else {
            panic!("{:?}", store.jumpserver_servers());
        };
        assert_eq!(server.base_url.as_ref(), "https://jms.example.com");
        assert_eq!(server.ssh_port, 2222);
        assert_eq!(server.org.as_deref(), Some("org-1"));
        assert!(matches!(
            &server.auth,
            JumpServerAuth::Password { username } if username.as_ref() == "admin"
        ));
        let saved = secrets.get(&server.secret()).unwrap();
        assert_eq!(saved.as_deref().map(String::as_str), Some("the-password"));
    });
}

#[gpui_kit::test]
async fn a_row_of_an_already_imported_account_is_not_offered_again(cx: &mut TestAppContext) {
    let secrets = Arc::new(InMemorySecretStore::default());
    let mut store = HostStore::empty().with_secrets(secrets);
    // The source and one of its assets, as an earlier import left them.
    // Through the data's own methods: the store's settle a context.
    let server = HostData::insert_jumpserver_server(
        &mut store,
        shellrs::host::JumpServerServerDraft {
            name: "jms.example.com · 默认组织".into(),
            base_url: "https://jms.example.com".into(),
            org: Some("org-1".into()),
            org_name: Some("默认组织".into()),
            auth: JumpServerAuth::Password {
                username: "admin".into(),
            },
            ssh_port: 2222,
        },
    );
    HostData::insert(
        &mut store,
        shellrs::host::HostDraft::new(
            "web-01（root）",
            "10.0.1.1",
            22,
            "root",
            AuthKind::NoPassword,
            None,
        )
        .with_route(Route::JumpServer(JumpServerRoute::new(
            server, "asset-1", "acc-root",
        ))),
    );
    let (handle, workspace) = open_workspace_with_store(cx, store);
    open_wizard(cx, handle, &workspace);
    fill_form(cx, handle);
    read_rows(cx, handle).await;

    // The web-01 root row is marked 已导入 and cannot be ticked; db-01 is
    // new. The source written on import is the saved one, not a twin.
    in_frame(cx, handle, |window, _| {
        let imported = (0..3usize)
            .find(|ix| {
                window
                    .find(("jms-status", *ix))
                    .label()
                    .is_some_and(|status| status == "已导入")
            })
            .expect("the imported row is marked");
        assert_eq!(window.find(("jms-select", imported)).checked(), Some(false));
    });

    in_frame(cx, handle, |window, cx| window.click("commit", cx));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| {
        let store = workspace.store().read(cx);
        let names: Vec<&str> = store
            .hosts()
            .iter()
            .map(|host| host.name.as_ref())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert_eq!(store.jumpserver_servers().len(), 1, "no twin source");
    });
}

#[gpui_kit::test]
async fn the_menu_entry_opens_the_wizard_reading_the_real_api(cx: &mut TestAppContext) {
    // The action goes to the production wizard; nothing is read here, so
    // the form is what shows.
    let (handle, workspace) = open_workspace(cx);
    in_frame(cx, handle, |window, cx| {
        window.dispatch_action(Box::new(ImportJumpServer), cx)
    });
    cx.wait_for(handle.into(), Duration::from_secs(2), |window, cx| {
        window.render_frame(cx);
        window.try_find("jms-url").is_some()
    })
    .await;
    let _ = &workspace;
}

/// The production fetcher, on the executor the wizard runs it on: what
/// 「连接」 does with the real `ApiFetch`. It must get as far as failing to
/// connect — a panic here (an HTTP client with no runtime of its own, say)
/// is what would crash the app.
#[gpui_kit::test]
async fn connecting_with_the_real_api_fails_to_reach_the_host_rather_than_panicking(
    cx: &mut TestAppContext,
) {
    let (handle, workspace) = open_workspace(cx);
    in_frame(cx, handle, |window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_jumpserver_import(
                std::sync::Arc::new(shellrs::jumpserver::ApiFetch),
                window,
                cx,
            )
        });
    });
    in_frame(cx, handle, |window, cx| {
        for (field, text) in [
            // Nothing listens on this port: the call fails, it does not panic.
            ("jms-url", "http://127.0.0.1:1"),
            ("jms-user", "admin"),
            ("jms-password", "admin"),
        ] {
            window.click(field, cx);
            window.input(text, cx);
        }
        window.click("jms-connect", cx);
    });
    cx.wait_for(handle.into(), Duration::from_secs(10), |window, cx| {
        window.render_frame(cx);
        window.try_find("jms-error").is_some()
    })
    .await;
}

/// A real bastion, given in `SHELLRS_TEST_JMS_URL` / `_USER` /
/// `_PASSWORD` (a normal account that may connect to at least one asset):
/// the wizard's own read, as 「连接」 and 「导入」 drive it, with the
/// production fetcher. Skipped unless the first variable is set; run with
/// `-- --include-ignored`.
#[gpui_kit::test]
#[ignore = "needs SHELLRS_TEST_JMS_URL, SHELLRS_TEST_JMS_USER and SHELLRS_TEST_JMS_PASSWORD"]
async fn a_real_bastion_imports_through_the_wizards_own_read(cx: &mut TestAppContext) {
    let Ok(url) = std::env::var("SHELLRS_TEST_JMS_URL") else {
        return;
    };
    let user = std::env::var("SHELLRS_TEST_JMS_USER").unwrap_or_else(|_| "admin".into());
    let password = std::env::var("SHELLRS_TEST_JMS_PASSWORD").unwrap_or_else(|_| "ChangeMe".into());
    let secrets = Arc::new(InMemorySecretStore::default());
    let store = HostStore::empty().with_secrets(secrets.clone());
    let (handle, workspace) = open_workspace_with_store(cx, store);
    in_frame(cx, handle, |window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_jumpserver_import(
                std::sync::Arc::new(shellrs::jumpserver::ApiFetch),
                window,
                cx,
            )
        });
    });
    in_frame(cx, handle, |window, cx| {
        for (field, text) in [
            ("jms-url", url.as_str()),
            ("jms-user", user.as_str()),
            ("jms-password", password.as_str()),
        ] {
            window.click(field, cx);
            window.input(text, cx);
        }
        window.click("jms-connect", cx);
    });
    // Either the organization step (several organizations) or the
    // preview's first row (one, or listing was refused).
    cx.wait_for(handle.into(), Duration::from_secs(30), |window, cx| {
        window.render_frame(cx);
        window.try_find("jms-next").is_some()
            || window.try_find(("jms-status", 0usize)).is_some()
            || window.try_find("jms-error").is_some()
    })
    .await;
    in_frame(cx, handle, |window, _| {
        assert!(
            window.try_find("jms-error").is_none(),
            "the bastion refused the read"
        );
    });
    if in_frame(cx, handle, |window, _| {
        window.try_find("jms-next").is_some()
    }) {
        in_frame(cx, handle, |window, cx| window.click("jms-next", cx));
    }
    cx.wait_for(handle.into(), Duration::from_secs(30), |window, cx| {
        window.render_frame(cx);
        window.try_find(("jms-status", 0usize)).is_some()
    })
    .await;
    in_frame(cx, handle, |window, cx| window.click("commit", cx));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| {
        let store = workspace.store().read(cx);
        let imported: Vec<_> = store
            .hosts()
            .iter()
            .filter(|host| matches!(host.route, Route::JumpServer(_)))
            .collect();
        assert!(!imported.is_empty(), "nothing imported");
        let [server] = store.jumpserver_servers() else {
            panic!("{:?}", store.jumpserver_servers());
        };
        assert_eq!(server.base_url.as_ref(), url.trim());
        assert!(secrets.get(&server.secret()).unwrap().is_some());
    });
}
