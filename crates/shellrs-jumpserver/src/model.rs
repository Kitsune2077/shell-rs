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
    /// A builtin organization — `Default`, `SYSTEM` — as opposed to one a
    /// person made. The builtin `Default` holds most people's assets, so
    /// this alone does not make an organization one to skip.
    #[serde(default)]
    pub internal: bool,
    /// The builtin `Default` organization: where an account lives unless
    /// it is put in another. Whatever `internal` says, it is a real one.
    #[serde(default)]
    pub is_default: bool,
}

impl Org {
    /// The builtin `SYSTEM` organization, which holds service accounts
    /// rather than people's assets: the web UI does not offer it, and
    /// neither does the import. `Default` is internal too, hence the two
    /// flags rather than one.
    pub fn is_system(&self) -> bool {
        self.internal && !self.is_default
    }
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
    /// The group path this node stands for: `生产/华东`. A `full_value` is
    /// rooted at the organization's own node — `/DEFAULT/生产/华东` for an
    /// organization called DEFAULT — and that first part is no group: a
    /// node directly under it is no group at all.
    pub fn path(&self) -> String {
        let full_value = self.full_value.trim();
        if full_value.is_empty() {
            return String::new();
        }
        let parts: Vec<&str> = full_value
            .split('/')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect();
        parts.iter().skip(1).copied().collect::<Vec<_>>().join("/")
    }
}

/// The platform an asset runs: its name is what the web UI shows, such as
/// `Linux`, `CentOS`, `Windows`. The server's `id` is a number, and the
/// client never needs it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Platform {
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
    /// What the bastion calls the account when it hands out a connection
    /// token: its id on JumpServer 5, its username on 3. A virtual account
    /// (`@USER`) is its own alias everywhere.
    #[serde(default)]
    pub alias: String,
    #[serde(default)]
    pub secret_type: Option<String>,
}

impl Account {
    /// The name a connection token must use for this account. Servers
    /// differ — 5 matches the alias against the account id, 3 against the
    /// account's own alias (its username) — so the alias the detail gives
    /// is the one value both take; a server that does not say falls back
    /// to the id it always had.
    pub fn token_name(&self) -> &str {
        match self.alias.trim() {
            "" => self.id.trim(),
            alias => alias,
        }
    }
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

    /// How the client connects, as newer servers require it to be named:
    /// koko's SSH client, or its SFTP client. Older servers take it as an
    /// extra field and ignore it.
    pub fn connect_method(self) -> &'static str {
        match self {
            ProtocolKind::Ssh => "ssh_client",
            ProtocolKind::Sftp => "sftp_client",
        }
    }
}

/// A minted connection token: its id is what an SSH client hands the
/// bastion host as the user name on its terminal port.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ConnectionToken {
    pub id: String,
}
