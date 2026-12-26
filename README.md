# Kestrel Desktop

Sorts a family's photos and videos into sensible folders, without losing one.
Everything happens on your own computer. Nothing is uploaded.

## Download

| Windows 10 and 11 | macOS |
| ----------------- | ----- |
| [Installer](https://github.com/WeaponizedLego/kestrel-desktop/releases/latest/download/Kestrel-Windows-Setup.exe) or [single file, nothing to install](https://github.com/WeaponizedLego/kestrel-desktop/releases/latest/download/Kestrel-Windows-Portable.exe) | [Disk image](https://github.com/WeaponizedLego/kestrel-desktop/releases/latest/download/Kestrel-macOS.dmg), for Apple and Intel processors |

Kestrel is free. It is not signed with a paid certificate yet, so your computer
warns you the first time:

- **Windows:** choose **More info**, then **Run anyway**. Smart App Control, if
  it is on, blocks Kestrel completely.
- **macOS:** open Kestrel once, then go to **System Settings > Privacy &
  Security** and choose **Open Anyway**.

If the single file does not open on an older Windows 10, use the installer. It
adds Microsoft's WebView2, which Kestrel needs.

## Your files

Copies are read back and compared before they count. Originals are deleted only
after a move, and only if you confirm. [All safety rules](docs/safety.md).

Kestrel is not a backup. Keep one, especially of photos you can't replace.

## Development

You need [Rust](https://rustup.rs), [Node.js](https://nodejs.org) 24, pnpm 12 and
Tauri's [system requirements](https://v2.tauri.app/start/prerequisites/).

```
pnpm install
pnpm dev                 # run the app
pnpm ui:build            # needed once before the tests
cargo test --workspace   # also writes the TypeScript types
```

Start with [the architecture](docs/architecture.md) and [the safety
rules](docs/safety.md).

### Releasing

1. Change `version` in `Cargo.toml`, run `cargo check`, and commit both
   `Cargo.toml` and `Cargo.lock`.
2. Push a tag with the same version: `git tag v0.2.0`, then
   `git push origin v0.2.0`.

GitHub tests and builds Windows and macOS, then publishes the release. If any
step fails, nothing is published. A version such as `0.2.0-beta.1` becomes a
pre-release, which the download links above skip.
