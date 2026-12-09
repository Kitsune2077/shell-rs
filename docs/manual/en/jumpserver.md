---
title: "Import from JumpServer"
description: "Connect ShellRS to the open-source JumpServer bastion: read the assets and accounts your account may use with a password or an API key, import them as hosts entered through the bastion, and use double-click, SFTP and the external CLI — the assets' own credentials never leave the bastion."
sidebar:
  order: 75
---

ShellRS can read assets from a [JumpServer](https://github.com/jumpserver/jumpserver) bastion and add them, with their accounts, as saved hosts: a double-click opens a terminal through the bastion, and SFTP and the external CLI work as they do for any host. Every connection mints a one-time token at the bastion, so the assets' own credentials stay there, and every session is audited there. Community Edition works: verified on 3.10.24 and 5.2.1, and 4.x speaks the same API.

This is not [Opening from a bastion host](opening-from-a-bastion-host.md): there the bastion launches ShellRS with an `ssh://` link; here ShellRS itself reads the bastion's API.

## Before you start

- The bastion's API is reachable from this computer (usually HTTPS on 443, `https://<bastion>`).
- **A password login** calls the API with that user's login name and password on the bastion. An account with MFA turned on fails this way (a stored password cannot answer a one-time code); use an API key instead.
- **An API key (AccessKey)** is made under 访问密钥 / Access Keys on the bastion's profile page; the secret is shown once. It is not affected by MFA and stays valid, so it is the everyday choice.
- Importing shows the assets the account may **connect** to: it needs the asset permission and the connection-token permission (`authentication.add_connectiontoken`, which ordinary users have). Assets without permission do not appear.
- ShellRS never reads the assets' stored passwords: the bastion supplies them when it opens a session, so a bastion that forbids viewing them is fine.

## Connecting

Choose 从 JumpServer 导入… in the empty area of the host list's context menu, or from the 「⋯」 menu above it, and fill in:

- **Bastion address**: such as `https://jms.example.com`, with the scheme.
- **Authentication**: username and password, or an API key (AccessKey) with its ID and secret.

Choose **Connect**: ShellRS checks the login and then reads the assets. The 已保存的 JumpServer field lists the sources imported before; picking one fills the address and user, and an empty password uses the saved one.

A refused login says why — a wrong password, a locked account, a deleted Access Key, an MFA account and so on, in the bastion's own words.

## Organizations

When the account belongs to several organizations, pick one after connecting and then choose **Read assets**. Assets, accounts and tokens all live inside an organization, so each organization is imported once; importing another means running the wizard again, and both sources are kept. An account with a single organization is not asked: the read names that organization in every request. Neither is one whose role may not list organizations: the wizard reads the account's own (current) organization, as the web UI does. Only the builtin system organization (SYSTEM) is left out; the builtin Default one holds assets and is offered like any other.

## Choosing the assets

The read shows a table of 名称 / 分组 / 地址 / 端口 / 账号 / 状态:

- **One row is one account of one asset.** An asset with several accounts lists them row by row, the name carrying the account (`web-01（root）`); the first account of each asset is picked and the rest are yours to tick.
- **Group** comes from the bastion's asset tree as a path such as `Production/East`, and can be edited. Groups that are not there are made.
- **Port** is the asset's SSH port.
- **已导入 / Imported already** rows are greyed and cannot be ticked: that asset and account of this bastion has been imported before.
- Assets with no SSH protocol (database- or RDP-only machines) are left out.

A big organization takes a while: the table says 正在读取有权限的资产列表… (reading the permitted asset list) and then 正在读取资产 12 / 534… (reading the assets). Each asset's port and accounts come from its own detail, a few read at a time; if some cannot be read (a timeout, an asset removed meanwhile) the table says how many and lists the rest. Closing the dialog stops the read, and every request has a timeout, so a bastion that stops answering never leaves the page spinning.

Choose **Import** and the hosts are made, with one JumpServer source and its password or Access Key kept in the system keychain.

## Using the imported hosts

- **Double-click** opens a terminal, as for any host, with tabs, recording, snippets, broadcast and the rest.
- **SFTP** (Open SFTP from the tab's menu, or ⌘⇧F) opens a connection of its own through the bastion: browsing, upload, download and resuming all work — provided the asset serves SFTP on the bastion (a Linux host made in the web UI has the sftp protocol by default; one made through the API with SSH alone does not). Without it the bastion refuses an SFTP token and the SFTP tab cannot connect; the terminal is unaffected.
- The **external CLI**'s `shellrs exec <host-id> "<command>"`, `upload`, `download` and `sync` all work.
- **Test connection** mints a token first, and says what the bastion refused when it does.
- Editing the host renames it, moves it, or changes its notes; its connection shows as 经 JumpServer / Through JumpServer and cannot be switched to direct here. To change the way, import it again.

## Limitations

- **One channel per terminal**: an imported host's terminal opens its shell and nothing beside it — no system probe (the tree shows the platform the bastion names), and the right sidebar does not offer the tools that need a channel of their own (tmux, Docker, Kubernetes, services, processes, network connections, the system monitor, GPU/NPU, history, files). SFTP and the external CLI are unaffected.
- **A token per connection**: each connection — reconnects, duplicated tabs, resumed transfers — mints a new token at the bastion, which must be reachable. The token's lifetime is the bastion's choice (usually minutes), and the session ends when it expires.
- **Not synced**: hosts entered through a bastion do not travel between devices; import them on each computer.
- **`exec --terminal` works**; a plain `exec` that the bastion's command filter holds back can be run there instead.
- An account can import only the organization it can read; pick another and run the wizard again for that one.
- With thousands of assets on a slow bastion the read takes minutes; the progress shows how far it is. Closing the dialog stops it, and importing again greys out the rows already imported.
- Assets deleted or re-permissioned on the bastion do not update the imported hosts by themselves: import again — imported rows are greyed, and new ones are added.
