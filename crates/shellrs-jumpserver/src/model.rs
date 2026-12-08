//! What the JumpServer API answers with, read leniently: fields this
//! client does not know are ignored, and fields older or newer servers
//! spell differently have their aliases.

use serde::Deserialize;

/// An organization (组织): assets, nodes and accounts all live inside one,
/// chosen per request with the `X-JMS-ORG` header.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Org {
    pub id: String,
    #[serde(default)]
    pub name: String,
}

/// A node (资产树节点). The tree the API returns is flat; a node's place is
/// its `full_value`, the names above it joined by `/`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Node {
    pub id: String,
    #[serde(default)]
    pub full_value: String,
    /// When `full_value` is missing (older servers), the node's own name.
    #[serde(default)]
    pub name: String,
}

impl Node {
    /// The group path this node stands for: `生产/华东`.
    pub fn path(&self) -> String {
        match self.full_value.trim() {
            "" => self.name.trim().to_string(),
            path => path.trim().to_string(),
        }
    }
}

/// The platform an asset runs: its name is what the web UI shows, such as
/// `Linux`, `CentOS`, `Windows`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Platform {
    pub id: String,
    #[serde(default)]
    pub name: String,
}

/// A node an asset sits in, as the assets list names it: an object with an
/// id, or on older servers just the id.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum NodeRef {
    Object { id: String },
    Id(String),
}

impl NodeRef {
    pub fn id(&self) -> &str {
        match self {
            NodeRef::Object { id } => id,
            NodeRef::Id(id) => id,
        }
    }
}

/// An asset the current user may connect to, as the list names it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Asset {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub platform: Option<Platform>,
    #[serde(default)]
    pub nodes: Vec<NodeRef>,
    #[serde(default = "default_true")]
    pub is_active: bool,
}

fn default_true() -> bool {
    true
}

/// A protocol an asset serves, with its port.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Protocol {
    pub name: String,
    #[serde(default = "default_port")]
    pub port: u16,
}

fn default_port() -> u16 {
    22
}

/// An account an asset may be entered with, as the asset's detail names
/// the ones this user may use. `username` is what the asset's login shows;
/// `secret_type` says how it logs in (`password`, `ssh_key`, …).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Account {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub secret_type: Option<String>,
}

/// One asset with everything an import needs: the protocols it serves and
/// the accounts this user may enter it with.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct AssetDetail {
    /// `permed_protocols` on current servers, `protocols` as the fallback.
    #[serde(default, rename = "permed_protocols", alias = "protocols")]
    pub protocols: Vec<Protocol>,
    /// `permed_accounts` on current servers, `accounts` as the fallback.
    #[serde(default, rename = "permed_accounts", alias = "accounts")]
    pub accounts: Vec<Account>,
}

impl AssetDetail {
    /// The port the asset's SSH serves, when it names one.
    pub fn ssh_port(&self) -> Option<u16> {
        self.protocols
            .iter()
            .find(|protocol| protocol.name.eq_ignore_ascii_case("ssh"))
            .map(|protocol| protocol.port)
    }
}

/// The protocol a connection token is minted for: a terminal's SSH, or an
/// SFTP client's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtocolKind {
    Ssh,
    Sftp,
}

impl ProtocolKind {
    /// The API's spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            ProtocolKind::Ssh => "ssh",
            ProtocolKind::Sftp => "sftp",
        }
    }
}

/// A minted connection token: its id is what an SSH client hands the
/// bastion host as the user name on its terminal port.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ConnectionToken {
    pub id: String,
}
