//! JumpServer 堡垒机: the sources hosts behind one are entered through. A
//! source is one bastion at one organization: its API address, how to
//! authenticate that API, and where the bastion's terminal (koko) listens.
//! Hosts imported from it carry a [`JumpServerRoute`]; the connection
//! mints a short-lived connection token at the bastion and logs in at its
//! terminal port as the token, so the asset's own credentials never leave
//! the bastion and every session is audited there.

use gpui_shared_string::SharedString;

use crate::model::HostOs;
use crate::secrets::SecretRef;

use super::{JumpServerServerId, PublicId};

/// How a source authenticates its bastion's API. The secret itself is in
/// the keychain either way, named by [`JumpServerServer::secret`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JumpServerAuth {
    /// The user's password, exchanged for a Bearer token. An account that
    /// wants a one-time code cannot work this way; an AccessKey is the way.
    Password { username: SharedString },
    /// An AccessKey from the bastion's profile page; every request is
    /// signed with it.
    AccessKey { id: SharedString },
}

impl JumpServerAuth {
    /// The stored spelling of the kind, kept apart from any label.
    pub fn kind_as_str(&self) -> &'static str {
        match self {
            JumpServerAuth::Password { .. } => "password",
            JumpServerAuth::AccessKey { .. } => "access-key",
        }
    }
}

/// The values the import wizard commits for a source. Never holds a
/// secret: that goes straight to the keychain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpServerServerDraft {
    pub name: SharedString,
    /// The bastion's API address, such as `https://jms.example.com`.
    pub base_url: SharedString,
    /// The organization the import worked in, by its id; `None` when the
    /// bastion has only the one, or it never said.
    pub org: Option<SharedString>,
    /// The organization's name, for the source list and the tree.
    pub org_name: Option<SharedString>,
    pub auth: JumpServerAuth,
    /// The bastion's terminal port, 2222 as JumpServer sets it up.
    pub ssh_port: u16,
}

impl JumpServerServerDraft {
    /// Whether `self` and `other` are the same bastion at the same
    /// organization: re-importing finds a saved source rather than making
    /// a twin of it. The address is read without its case and its
    /// trailing slash, as a host name is typed either way.
    pub fn is_same(&self, other: &Self) -> bool {
        normalize_url(&self.base_url) == normalize_url(&other.base_url)
            && self.org.as_ref().map(|org| org.trim()) == other.org.as_ref().map(|org| org.trim())
    }
}

/// The address without its trailing slashes, for comparing two spellings
/// of one.
fn normalize_url(url: &str) -> String {
    let mut url = url.trim().to_string();
    while url.ends_with('/') {
        url.pop();
    }
    url.to_lowercase()
}

/// A saved JumpServer source.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct JumpServerServer {
    pub id: JumpServerServerId,
    /// Names the source's secret in the keychain. Random rather than
    /// derived from `id`, which can come back after a restart: a new
    /// source must never find the secret an old one left behind.
    pub keychain_id: PublicId,
    pub name: SharedString,
    pub base_url: SharedString,
    pub org: Option<SharedString>,
    pub org_name: Option<SharedString>,
    pub auth: JumpServerAuth,
    pub ssh_port: u16,
    pub sort_order: i64,
    pub edited_ms: u64,
}

impl JumpServerServer {
    /// A source with a fresh keychain id. The store makes sure it is not
    /// one another source already has.
    pub fn new(id: JumpServerServerId, draft: JumpServerServerDraft) -> Self {
        Self {
            id,
            keychain_id: PublicId::generate(),
            name: draft.name,
            base_url: draft.base_url,
            org: draft.org,
            org_name: draft.org_name,
            auth: draft.auth,
            ssh_port: draft.ssh_port,
            sort_order: 0,
            edited_ms: 0,
        }
    }

    /// Where the source's secret lives in the keychain: the login
    /// password's, or the AccessKey secret's.
    pub fn secret(&self) -> SecretRef {
        SecretRef::jumpserver(self.keychain_id.as_str())
    }

    /// The editable fields, for re-importing over it.
    pub fn draft(&self) -> JumpServerServerDraft {
        JumpServerServerDraft {
            name: self.name.clone(),
            base_url: self.base_url.clone(),
            org: self.org.clone(),
            org_name: self.org_name.clone(),
            auth: self.auth.clone(),
            ssh_port: self.ssh_port,
        }
    }

    /// The host the bastion's terminal port is dialed at: the base URL's
    /// own host name, without its scheme, port and path. `None` when the
    /// address does not name one, which the form refuses to save.
    pub fn ssh_host(&self) -> Option<String> {
        url::Url::parse(self.base_url.trim())
            .ok()?
            .host_str()
            .map(str::to_string)
    }
}

/// The `HostOs` a JumpServer platform's name maps to, for the mark in the
/// host tree: the bastion knows the platform before anyone connects, and a
/// host behind one is not probed (its terminal carries the shell alone).
/// `None` for a name this build has no mark for (`AIX`, `Solaris`,
/// `Unix`, a database).
pub fn host_os_of_platform(name: &str) -> Option<HostOs> {
    // Letters and digits alone, lowercased: `openSUSE 15`, `CentOS 7.9`
    // and `macOS` all meet their spelling here.
    let name: String = name
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .collect::<String>()
        .to_lowercase();
    // The bastion names a platform with its version as often as not
    // (`CentOS 7.9`, `openSUSE 15`): an alias matches the whole name or
    // its start, with a digit right after it — `linuxmint` is no `linux`.
    let starts = |alias: &str| {
        name == alias
            || (name.starts_with(alias)
                && name
                    .as_bytes()
                    .get(alias.len())
                    .is_some_and(|next| next.is_ascii_digit()))
    };
    // The longer spellings first, where one starts with another.
    let os = if starts("rockylinux") || starts("rocky") {
        HostOs::Rocky
    } else if starts("almalinux") || starts("alma") {
        HostOs::Alma
    } else if starts("archlinux") || starts("arch") {
        HostOs::Arch
    } else if starts("alpinelinux") || starts("alpine") {
        HostOs::Alpine
    } else if starts("kalilinux") || starts("kali") {
        HostOs::Kali
    } else if starts("raspberrypi") || starts("raspbian") {
        HostOs::Raspbian
    } else if starts("opensuse") || starts("suse") {
        HostOs::Suse
    } else if starts("ubuntu") {
        HostOs::Ubuntu
    } else if starts("debian") {
        HostOs::Debian
    } else if starts("fedora") {
        HostOs::Fedora
    } else if starts("redhat") || starts("rhel") {
        HostOs::RedHat
    } else if starts("centos") {
        HostOs::CentOs
    } else if starts("gentoo") {
        HostOs::Gentoo
    } else if starts("manjaro") {
        HostOs::Manjaro
    } else if starts("linux") {
        HostOs::Linux
    } else if starts("macos") || starts("mac") || starts("darwin") {
        HostOs::MacOs
    } else if starts("windows") || starts("win") {
        HostOs::Windows
    } else if starts("freebsd") {
        HostOs::FreeBsd
    } else if starts("openbsd") {
        HostOs::OpenBsd
    } else if starts("netbsd") {
        HostOs::NetBsd
    } else {
        return None;
    };
    Some(os)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(base_url: &str, org: Option<&str>) -> JumpServerServerDraft {
        JumpServerServerDraft {
            name: SharedString::from("堡垒机"),
            base_url: SharedString::from(base_url),
            org: org.map(|org| SharedString::from(org.to_string())),
            org_name: org.map(|org| SharedString::from(org.to_string())),
            auth: JumpServerAuth::AccessKey {
                id: SharedString::from("key-id"),
            },
            ssh_port: 2222,
        }
    }

    #[test]
    fn the_same_bastion_and_organization_are_the_same_source() {
        let one = draft("https://jms.example.com/", Some("org-1"));
        assert!(one.is_same(&draft("https://JMS.example.com", Some("org-1"))));
        assert!(!one.is_same(&draft("https://jms.example.com", Some("org-2"))));
        assert!(!one.is_same(&draft("https://other.example.com", Some("org-1"))));
        assert!(
            draft("https://jms.example.com", None).is_same(&draft("https://jms.example.com", None))
        );
    }

    #[test]
    fn the_ssh_host_is_the_urls_own() {
        let server = JumpServerServer::new(
            JumpServerServerId(1),
            draft("https://jms.corp.cn/jms/", None),
        );
        assert_eq!(server.ssh_host().as_deref(), Some("jms.corp.cn"));
        let bad = JumpServerServer::new(
            JumpServerServerId(2),
            JumpServerServerDraft {
                base_url: "not a url".into(),
                ..draft("https://x", None)
            },
        );
        assert_eq!(bad.ssh_host(), None);
    }

    #[test]
    fn platform_names_map_to_their_marks() {
        for (name, os) in [
            ("Linux", Some(HostOs::Linux)),
            ("CentOS 7.9", Some(HostOs::CentOs)),
            ("openSUSE 15", Some(HostOs::Suse)),
            ("macOS", Some(HostOs::MacOs)),
            ("Windows", Some(HostOs::Windows)),
            ("RedHat", Some(HostOs::RedHat)),
            ("AIX", None),
            ("MySQL", None),
        ] {
            assert_eq!(host_os_of_platform(name), os, "{name}");
        }
    }
}
