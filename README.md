# GTA VI Save Manager

A tiny, fast Windows save manager written in Rust (egui). Manage multiple
saves for the game: export, name and organise them, and swap between them in one click.

Runner/launcher agnostic: on first launch you choose the folder where your
game stores its saves, and the app works from there.

## Features

- **Export** the current game save under any name into a local library.
- **Swap** to any exported save: it is restored into the game's save folder.
- **New save** starts a fresh game with an empty save folder.
- **Duplicate** any save under a new name.
- **Never loses progress**: before switching, unsaved progress is flushed to the
  active slot (or to an automatic backup slot if the current save is untracked).
- **Sync on launch**: the app hashes (BLAKE3) the live save and the active slot.
  If they differ (e.g. you played while the app was closed), the slot is updated automatically.
- Single ~8 MB executable, no installer, no runtime.

## Where things are stored

| What | Location |
| --- | --- |
| Library & state | `%APPDATA%\GtaSaveManager\` |
| Live game saves | The folder you pick on first launch |

The source folder is required on first launch and can be changed any time with the
**Change** button next to the source path (this also stops tracking the previous save).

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
