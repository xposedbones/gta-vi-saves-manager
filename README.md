# GTA VI Save Manager

A tiny, fast Windows save manager written in Rust (egui). Manage multiple
saves for the game: export, name and organise them, and swap between them in one click.

Runner/launcher agnostic: on first launch you choose the folder where your
game stores its saves, and the app works from there.

![GTA VI Save Manager with three save folders and a starred primary](docs/screenshot.png)

*Screenshot uses dummy data.*

## Features

- **Export** the current game save under any name into a local library.
- **Swap** to any exported save: it is restored into the game's save folder.
- **New save** starts a fresh game with an empty save folder.
- **Duplicate** any save under a new name.
- **Never loses progress**: before switching, unsaved progress is flushed to the
  active slot (or to an automatic backup slot if the current save is untracked).
- **Sync on launch**: the app hashes (BLAKE3) the live save and the active slot.
  If they differ (e.g. you played while the app was closed), the slot is updated automatically.
- **Multiple save folders**: add one folder per launcher. The folder with the most
  recent save is copied to all the others on launch, or any time via **Sync now**.
  Swap / New save write to every folder. If a folder holds progress that isn't in
  your library, it is backed up to an automatic slot before being overwritten.
- Single ~8 MB executable, no installer, no runtime.

## Where things are stored

| What | Location |
| --- | --- |
| Library & state | `%APPDATA%\GtaSaveManager\` |
| Live game saves | The folder(s) you pick (one per launcher) |

A source folder is required on first launch. Add more with **＋ Add folder** and
stop managing one with **✕** (its files are left untouched).
Click the **☆** next to a folder to make it the **primary** (★): its save then always
overrides the other folders when syncing, even if another folder has newer files.
Without a primary, the folder with the newest save wins.

## Build

Requires Rust (stable) on Windows.

```
cargo run --release
cargo test
```

The binary is produced at `target/release/gta-vi-saves-manager.exe`.
Tagging a release (`git tag v0.1.0 && git push --tags`) builds and attaches the
executable via GitHub Actions.

## Notes

- **Close the game before switching saves.** The app does not detect a running game.
- Back up your saves before first use; this tool overwrites the live save folder when you press *Swap*.
- Unofficial; not affiliated with Rockstar Games, any launcher, or runner project.

## License

MIT
