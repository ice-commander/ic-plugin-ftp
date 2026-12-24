# FTP

An FTP connection kind for Ice Commander. A saved connection mounts the server
in a panel: listing, reading, writing, new folders, delete and rename.

## What it registers

- a connection kind, `ftp`, described by `src/ftp-fs/documents/ftp.json`; the
  host builds the form from that description;
- one asset, `ftp.svg`, under the owner `ic-ftp-fs`, shown in the connections
  list and the drives list.

It claims no file extensions and adds no columns, toolbar buttons or shell.

## The form

`name`, `folder`, `host`, `port`, `user`, `pass`, `remote_path`.

- `name`, `host` and `user` are required; `name` identifies the record.
- `port` is an integer from 1 to 65535; empty or unparsable input becomes 21.
- `pass` is masked and marked `secret`.
- `remote_path` is declared as `opens_at`: the panel opens there. It is not a
  prefix; the mount is the whole server.
- A connection is summarised as `user@host`, or `host` without a user.

Placeholders are `conn_manager.*` keys from the application's catalogues, with
English fallbacks in the description; the plugin ships no translations.

## Behaviour

- Paths are taken as absolute on the server: slashes at either end are trimmed
  and the result is prefixed with `/`. On Windows backslashes become `/` first.
  A name with a line break in it is refused.
- The control connection is opened on the first call and kept. A file on its way
  has a connection to itself, so the panel can list while it is copied; the
  connection is kept for later when the file is done.
- Before each call the connection is checked with `PWD`. A call that breaks off
  is retried once on a new connection; a refusal is reported as it came. A
  failed connect or login is not retried.
- The connect and response limits come from the application: 20 seconds unless
  it says otherwise, and 0 is no limit.
- Settings without a user log in as `anonymous`; without a password, an empty
  one is sent. Settings without a host are refused.
- A folder is listed by `CWD` into it and a bare `LIST`. Unix `ls -l` lines and
  DOS lines are told apart by their first character, and any other line is
  skipped. A name is everything after the date, spaces included; a link goes by
  its own name, without what it points at. `.` and `..` are dropped.
- Files travel in binary (`TYPE I`), piece by piece.
- Delete sends `DELE`, then `RMD`; a folder that is not empty is emptied first. A
  link to a folder is never entered.
- The reason for a failure is kept on the mount and returned by `last_error`.

## Known limitations

- Plain FTP only: no FTPS, so credentials travel in clear. Passive mode only.
- Listings carry no modification time and no permissions.
- A link is shown as a file, even one that leads to a folder.

## Building

```sh
./build.sh          # release build; libraries are copied into bin/
./test.sh           # cargo test --workspace
./deploy-local.sh   # copies bin/ libraries into the plugin folder
```

Cargo builds into `bin/target` (`.cargo/config.toml`). `ic-plugin-api` and
`ic-plugin-connection` come from
`https://github.com/ice-commander/plugin-api.git`, branch `main`.

`deploy-local.sh` installs into `~/Library/Application Support/ice-commander/plugins`
on macOS, `%APPDATA%/ice-commander/plugins` on Windows and
`${XDG_DATA_HOME:-~/.local/share}/ice-commander/plugins` elsewhere;
`IC_PLUGIN_DIR` overrides the target. It removes only libraries it deployed
earlier, as recorded in `bin/.deployed`. Then switch the plugin on in
**Settings → Plugins** and restart.

The reported version comes from `package.json`; `npm run gen-version` writes it
into `version.rs`.

## Licence

MIT or Apache-2.0, at your option, except the icon in `src/ftp-fs/assets/`,
which is from Icons8 — see [THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md).
Contributions are taken under the [DCO](DCO); sign off with `git commit -s`.
