# findAndRemove

A Windows command-line tool that finds every folder with a given name below a starting folder and shows how much space removing them would free. With `-D`, it moves each one to the Recycle Bin. It is handy for clearing out `node_modules`, `target`, `bin` or `obj` folders across many projects at once.

- **Fast:** searches on all CPU cores.
- **Recoverable:** folders go to the Recycle Bin and are never permanently deleted.
- **Careful:** removes nothing unless you pass `-D`, and then asks before removing each folder, unless you also pass `-S`.

## Install

You need Windows and [Rust](https://rustup.rs) 1.87 or newer. From the project folder, run:

```powershell
cargo install --path .
```

This puts `findAndRemove.exe` in `%USERPROFILE%\.cargo\bin`, which the Rust installer normally adds to your `PATH`.

To get a standalone program file instead, see [Create and use the release file](#create-and-use-the-release-file).

## Create and use the release file

The release file is a single optimized program, `findAndRemove.exe`, that runs on 64-bit Windows without Rust installed. If a PC reports that `VCRUNTIME140.dll` is missing, install the [Microsoft Visual C++ Redistributable](https://aka.ms/vs/17/release/vc_redist.x64.exe) on it.

1. From the project folder, build it:

   ```powershell
   cargo build --release
   ```

   This creates `target\release\findAndRemove.exe`.

2. Run it from the project folder:

   ```powershell
   .\target\release\findAndRemove.exe C:\Projects node_modules
   ```

3. Optionally, copy it somewhere permanent, such as `C:\Tools`:

   ```powershell
   New-Item -ItemType Directory -Force C:\Tools
   Copy-Item .\target\release\findAndRemove.exe C:\Tools
   C:\Tools\findAndRemove.exe . node_modules
   ```

   To run it as just `findAndRemove` from any folder, add `C:\Tools` to your `PATH`: search for "environment variables" in the Start menu, edit `Path` under your user variables, add the folder, then open a new terminal.

After changing the code, build again and replace any copies you made.

## Usage

```
findAndRemove <ROOT> <FOLDER_NAME> [-D [-S]]
```

| Argument | Meaning |
| --- | --- |
| `<ROOT>` | Folder to start from. Use `.` for the current directory. It is never removed itself. |
| `<FOLDER_NAME>` | Exact folder name to look for, ignoring case. Paths and wildcards are not accepted. |
| `-D`, `-d` | Delete: move matches to the Recycle Bin. Without it, matches are only listed with the space they use. |
| `-S`, `-s` | Silent: with `-D`, remove every match without asking. |
| `-h`, `--help` | Show the help text. |

### Examples

List each `node_modules` folder below the current directory and the space they use, without removing anything:

```powershell
findAndRemove . node_modules
```

Ask before removing each one:

```powershell
findAndRemove . node_modules -D
```

Remove them all without asking:

```powershell
findAndRemove C:\Projects node_modules -D -S
```

Put paths that contain spaces in quotes, without a trailing backslash:

```powershell
findAndRemove "C:\My Projects" node_modules
```

### Listing

Without `-D`, each match is listed with its file count and size, followed by the total:

```
C:\Projects\shop\node_modules
  38023 file(s), 286.1 MB
...

Nothing was removed. Deleting these 3 folder(s) would free 512.4 MB.
Run again with -D to move them to the Recycle Bin.
```

### Prompts

With `-D`, each match is shown with its file count and size:

```
[1/3] C:\Projects\shop\node_modules
  38023 file(s), 286.1 MB
  Move to Recycle Bin? [y]es / [N]o / [a]ll remaining / [q]uit:
```

Pressing Enter means no.

## What it will and won't touch

- If a match contains another folder of the same name, only the outer one is listed, and it is removed with everything inside it.
- Symbolic links and junctions are never matched or followed, so the search stays inside the starting folder.
- `$Recycle.Bin` and `System Volume Information` are skipped.
- If Windows cannot recycle a folder, for example because a file is in use or it is on a network share, the tool reports the failure, leaves the folder in place and continues with the next one.

Disk space is only freed once you empty the Recycle Bin.

## Exit codes

| Code | Meaning |
| --- | --- |
| `0` | Success, including when nothing matched, nothing was deleted or you skipped folders |
| `1` | A folder could not be removed, or the starting folder is not valid |
| `2` | Invalid arguments |

## Development

```powershell
cargo test
cargo run --release -- . node_modules
```

| File | Contents |
| --- | --- |
| `src/main.rs` | Arguments, prompts and removal |
| `src/scan.rs` | Parallel folder search and size totals |

Built with [walkdir](https://crates.io/crates/walkdir), [rayon](https://crates.io/crates/rayon) and [trash](https://crates.io/crates/trash).

## License

[MIT](LICENSE)
