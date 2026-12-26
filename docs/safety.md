# Safety rules

Kestrel handles photos that may be the only memory of someone. Losing one is
the worst thing this program can do. When a rule here conflicts with speed,
convenience or a feature, the rule wins.

## The rules

1. **One module touches files.** Only `core/src/files.rs` renames, copies or
   deletes. `clippy.toml` bans those calls everywhere else and CI fails on them.
2. **Nothing is ever overwritten.** Files are written under a temporary name and
   given their real name with a rename that fails if the name is taken.
3. **A copy counts only once it is verified.** The written file is flushed, read
   back past the operating system's cache, and compared by BLAKE3 hash. A read
   error is a failure, never a reason to ask the cache instead.
4. **Copy never changes the source.**
5. **Move is copy, verify, set aside, confirm, delete.** Originals are set aside
   by renaming them into a visible folder on their own drive, and only while
   their copy is still there. They stay there until the user confirms.
6. **Deleting re-checks both files.** Right before an original is deleted, both
   it and its copy are read in full again and must match the recorded hash. The
   copy must be a file of its own, not a link to the original.
7. **Intent is recorded before action.** Every file's planned destination is in
   the database before the first file is touched, and each step is recorded
   after it succeeds. Any step can be repeated safely after a crash.
8. **Doubt means stop.** A changed file, a failed read, a name already in use or
   a missing drive leaves the original where it is and is shown to the user.
9. **Never guess.** A photo without a trustworthy date is "unknown date". A file
   Kestrel does not recognise is left alone and listed.
10. **The right drive, or nothing.** Set-aside folders have a name of their own
    per job. If it is missing, another drive may have taken the same letter, so
    nothing is deleted or restored.
11. **An exact copy is byte-for-byte the same, with everything that belongs to
    it.** A photo and its edits are compared as one. Extra copies go through the
    same stages as any original and are checked against the kept photo.
12. **Similar is not the same.** Similar photos are only shown. One the user
    leaves out stays where it is, and is never set aside or deleted.
13. **Programs are not touched.** Other photo programs' libraries, Windows,
    Program Files, AppData and their macOS counterparts are skipped, even when a
    whole drive is chosen.

## Stages of one file

| Stage       | Original                | Copy     | Next                         |
| ----------- | ----------------------- | -------- | ---------------------------- |
| `planned`   | in place                | none     | copy and verify              |
| `copied`    | in place                | verified | set aside (move only)        |
| `set_aside` | in the set-aside folder | verified | delete on confirm, or restore |
| `deleted`   | gone                    | verified | finished                     |
| `restored`  | in place                | verified | finished                     |

There is no "failed" stage. A file that fails keeps the stage it reached, with
the error beside it, so running the job again retries it.

## Known limits

- Two copies on one failing drive are still one failing drive. Kestrel is not a
  backup.
- File contents, modified time and (on Windows and macOS) created time are kept.
  Finder tags, NTFS alternate streams and permissions are not copied.
- Of exact copies, only the kept file's name, folder and modified time survive.
- Some network drives can't be read past the cache. There, verification trusts
  what the operating system says.
- A drive that is an exact clone, made while a job was under way, can't be told
  from the real one.
