# Security policy

## Reporting a vulnerability

Please report it privately through [GitHub's private reporting](https://github.com/storytold/cadcraft/security/advisories/new), not in a public issue or pull request. Say which version you ran, on which platform, and how to reproduce it. A small sample file helps, as long as it holds nothing private.

Maintainers read reports as they arrive, but there is no fixed response time yet.

## Supported versions

Only the latest release gets security fixes. CADCraft is pre-alpha and moves quickly, so please check that a problem still exists there before reporting it.

## What counts

CADCraft treats these as untrusted, and a way past these defences is a vulnerability:

- **Drawing files.** Opening a DXF, DWG or other file must not run code, write outside the paths the user chose, or crash the app. Panics are bugs too, but memory exhaustion or a decoder abort on a crafted file is the more serious case.
- **AutoLISP in a drawing's folder.** A drawing must not run code that the user didn't choose to load.
- **The control channel.** It listens on loopback only and needs the session token from an owner-only file on every request. Another local account reaching it without that token is a vulnerability. The MCP bridge sends requests only to a server that proves it holds the token, so a program listening on the port in the app's place gets none.
- **Agent folders.** Unless the app was started with `--control`, agent requests in the open window are held to the folders of Options › AI Agents. So is a headless session made because the app is closed while the ArtCraft Launcher lets agents use CADCraft. `--automation-read-root` and `--automation-write-root` hold a headless session to the folders they name. In a headless session that uses the Options folders, each flag replaces only the folder of its own kind and the other stays. In any other headless session with only one flag, there is no folder of the other kind. The agent may read files only in the read and write folders, and write only in the write folders. [docs/mcp.md](docs/mcp.md) has the full rules and their limits.
- **Temporary and autosave files.** Autosave files are unsaved drawings: another account must not be able to read them or redirect a write through them.
- **Updates.** A release must not be replaceable by someone other than the project.

## Known limits

These are known and being worked on, so they don't need a report:

- An agent that is held to no folders can read and write any path the user can. This applies to the control channel of an app started with `--control` (#1585). It also applies to a headless `cadcraft-cli mcp` session without either flag above that doesn't use the folders of Options › AI Agents (#4017), for example one started with `--headless`, or one that runs because the launcher doesn't let agents use CADCraft.
- A local process without the token can hold the control channel's 16 connections for up to 10 seconds at a time, with at most 64 KiB of request line each, so it can keep an agent from reaching the app while it keeps reconnecting. It can't make the app run anything.
- The DWG worker process has no memory limit of its own yet, so a crafted file can use a lot of memory before it stops. It ends that one open or save, not the app.
- The web build has no autosave yet.

## What stays on your machine

Crash reports are written to the `crash-reports` folder in the settings folder and are never uploaded. They hold the version, the platform, the panic message and a stack trace, and a message can include a file path, so read a report before you attach it anywhere.
