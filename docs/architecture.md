# Architecture

Kestrel sorts a photo collection into sensible folders. It is a tool people
finish using, not a place where their photos live, so the result is ordinary
folders that need no Kestrel to open.

```
ui/          Vue. Shows state and sends commands. No file or sorting logic.
src-tauri/   The desktop shell. Turns commands into calls on core. No logic.
core/        Everything else. Knows nothing about windows or Tauri.
```

## Flow through core

```
scan ──► duplicates ──► folders ──► plan ──► jobs ──► files
find     exact and      group and   decide   run &    copy, set aside,
files    similar        suggest     targets  record   delete
```

| Module     | Owns                                                            |
| ---------- | --------------------------------------------------------------- |
| `relpath`  | Paths relative to a chosen folder, the form we store            |
| `scan`     | Finding media, and listing everything it left alone             |
| `taken`    | When a photo was taken, or that we do not know                  |
| `duplicates` | Byte-identical files, and which one to keep                   |
| `similar`  | Photos that look alike. Only ever a question for the user       |
| `folders`  | Sorting source folders into a few groups, with suggested names  |
| `plan`     | The exact destination of every file. Reads disk, changes nothing |
| `jobs`     | The database, and moving files through their stages             |
| `files`    | The only code that changes the user's files                     |
| `preview`  | Small pictures for the review screen                            |
| `progress` | Progress reports and cancelling                                 |
| `workers`  | Reading many files at once, surviving damaged ones              |

## Patterns

- **Types come from Rust.** `cargo test` writes `ui/src/bindings`. Never write a
  TypeScript copy of a Rust type by hand.
- **Decide first, act later.** Anything that needs judgement happens in `plan`,
  where the user can still look at it. `jobs` only carries out decisions.
- **Errors say what was being done, and to which file.** Users read them.
- **No abstraction without a second user.** No traits "for testing": tests use
  real temporary folders.
- **No dead code.** Unused code is a compile error.

## Shipping

Windows gets one `.exe` with the C runtime linked in, and an installer that adds
Microsoft's WebView2 where an older Windows 10 lacks it. macOS gets a `.app`.

Unsigned builds are blocked by Smart App Control on Windows and Gatekeeper on
macOS. Public releases need a code signing certificate on both.

## People

Face detection is not built yet. It should run entirely on the user's computer,
link its engine statically to keep the single file, and use models whose licence
allows redistribution. It adds suggestions; it must never move a file by itself.
