<p align="center">
  <a href="https://github.com/lacodda/kilna-plugin-rclone/actions"><img src="https://img.shields.io/github/actions/workflow/status/lacodda/kilna-plugin-rclone/ci.yml?style=flat-square" alt="CI"></a>
  <a href="https://github.com/lacodda/kilna-plugin-rclone/releases"><img src="https://img.shields.io/github/v/release/lacodda/kilna-plugin-rclone?style=flat-square" alt="Release"></a>
  <a href="https://github.com/lacodda/kilna-plugin-rclone/blob/main/LICENSE"><img src="https://img.shields.io/github/license/lacodda/kilna-plugin-rclone?style=flat-square" alt="License"></a>
</p>

> Keeps a [kilna](https://github.com/lacodda/kilna) space's files in anything [rclone](https://rclone.org) reaches: Google Drive, Dropbox, OneDrive, pCloud, an SFTP server and [dozens more](https://rclone.org/overview/).

kilna can keep a space's files in a cloud as well as on the disk, and free the disk of the ones you no longer work on. It talks to the cloud through a storage plugin. This one hands the work to the rclone installed on your computer, which keeps the sign-ins: neither kilna nor the plugin sees a password.

## Install

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/lacodda/kilna-plugin-rclone/main/tools/install.ps1 | iex
```

macOS and Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/lacodda/kilna-plugin-rclone/main/tools/install.sh | sh
```

The installer puts the plugin in kilna's `plugins` folder. `KILNA_PLUGIN_RCLONE_VERSION` pins a release, `KILNA_PLUGIN_RCLONE_DIR` another folder. It needs kilna v0.257 or later, and v1.25 to tidy the folders a move leaves empty.

## Using it

1. Install [rclone](https://rclone.org/downloads/) 1.66 or later: `winget install Rclone.Rclone`, `brew install rclone`, or your distribution's package.
2. Run `rclone config` in a terminal and add your storage. rclone opens the browser to sign in, and asks what to call it: `gdrive`, say.
3. In kilna: **Settings → Plugins → rclone**, and write that name as the remote.
4. **Settings → Files → Cloud**: choose **rclone** as the storage plugin and a folder, such as `/kilna/My space`. **Check** says whether it answers. Save the profile.

A file goes to the same place under that folder as it has under the space's media folder, so the cloud reads like the disk without kilna - unless the remote is one of rclone's `crypt` kind, which keeps names and contents to itself.

## Settings

| Key | Default | Meaning |
| --- | --- | --- |
| `remote` | empty | The remote's name, as `rclone listremotes` prints it. `gdrive:work` keeps everything inside the folder `work`; a bucket goes there too: `b2:my-bucket`. Left empty, the plugin says which there are. |
| `rclone` | empty | The folder rclone is in. Empty looks on the PATH and where installers put it. |

A configuration under a password needs `RCLONE_CONFIG_PASS` or `RCLONE_PASSWORD_COMMAND` in the environment kilna starts with. Everything else rclone reads from its configuration and from `RCLONE_…` variables works as usual: a bandwidth limit, your own client ID.

**Google Drive**: rclone says its shared client ID will be heavily limited from April 2027. [Make your own](https://rclone.org/drive/#making-your-own-client-id).

## What it does with rclone

| kilna asks | The plugin does |
| --- | --- |
| `put` | `copyto`, and answers with what `lsjson` then lists; a file already there is never written over |
| `get` | `copyto` to `.{name}.rclone` beside its place - a name kilna never lists - and moves it into place whole |
| `list` | `lsjson -R`; a document that has no size of its own, such as a Google one, is left out |
| `stat` | `lsjson --stat` |
| `remove` | `deletefile`, into the service's bin when rclone uses it; a folder is refused |
| `cancel` | deletes what a stopped transfer left |
| `move` | `moveto` inside the service; one that can neither move nor copy a file there is refused, since rclone would bring it down and send it again |
| `prune` | `rmdir` a folder a move left empty, asked what it holds just before |

When the sign-in has run out, the storage is full or nothing answers, the plugin says so in plain words, and kilna v1.27 rests its queue until it is put right.

## Status

Checked with every push against a real rclone on Linux and Windows: a folder on the disk, an encrypted remote and an S3 bucket, with names in any script and a file of 40 MB. Google Drive, Dropbox and OneDrive have not been tried with accounts of theirs; if one answers otherwise, an issue with its words helps.

To run the same checks against a remote of your own, see `tests/live.rs`.

## The protocol

A kilna plugin is an executable run once per call: `--manifest` prints what it offers, `run` reads one invocation on stdin and prints one outcome on stdout. A storage plugin names its service in the manifest and answers `put`, `get`, `list`, `stat`, `remove` and `cancel` with `"target": "storage"`; this one offers `move` and `prune` beyond them. See [Writing a plugin](https://lacodda.github.io/kilna/guides/writing-a-plugin/).

## License

MIT
