#![allow(non_snake_case)] // the binary is called findAndRemove

mod scan;

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

const USAGE: &str = "\
Find every folder with a given name below a root folder and show how much
space removing them would free. With -D, move them to the Recycle Bin.

USAGE:
    findAndRemove <ROOT> <FOLDER_NAME> [-D [-S]]

ARGS:
    <ROOT>           Folder to start from (it is never removed itself);
                     use . for the current directory
    <FOLDER_NAME>    Exact folder name to look for, case-insensitive

OPTIONS:
    -D, -d           Delete: move the folders to the Recycle Bin; without it
                     nothing is removed and the folders are only listed
    -S, -s           Silent: with -D, do not ask before removing each folder
    -h, --help       Show this help

EXAMPLES:
    findAndRemove . node_modules
    findAndRemove . node_modules -D
    findAndRemove c:\\Users\\Me\\Source\\Repos node_modules -D -S

EXIT CODES:
    0  success    1  some folders could not be removed    2  bad arguments";

#[derive(Debug, PartialEq)]
struct Args {
    root: PathBuf,
    name: String,
    delete: bool,
    silent: bool,
}

/// `Ok(None)` means help was requested.
fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Option<Args>, String> {
    let mut delete = false;
    let mut silent = false;
    let mut positional = Vec::new();
    for arg in args {
        match arg.to_str() {
            Some("-D" | "-d") => delete = true,
            Some("-S" | "-s") => silent = true,
            Some("-h" | "--help") => return Ok(None),
            Some(a) if a.starts_with('-') => return Err(format!("unknown option '{a}'")),
            // `"C:\My Folder\"` makes Windows treat \" as a literal quote and
            // swallow the remaining arguments.
            Some(a) if a.contains('"') => {
                return Err(
                    "stray quote in arguments; drop the trailing backslash from a quoted path"
                        .into(),
                );
            }
            _ => positional.push(arg),
        }
    }
    let [root, name] = <[OsString; 2]>::try_from(positional).map_err(|p| {
        format!(
            "expected <ROOT> and <FOLDER_NAME>, got {} argument(s)",
            p.len()
        )
    })?;
    let name = name
        .into_string()
        .map_err(|_| "folder name is not valid Unicode")?;
    if root.is_empty() {
        return Err("root folder is empty".into());
    }
    if name.trim().is_empty() || name == "." || name == ".." {
        return Err(format!("'{name}' is not a folder name"));
    }
    if name.contains(['\\', '/', ':', '*', '?', '<', '>', '|']) {
        return Err(format!(
            "'{name}' must be a plain folder name, not a path or wildcard"
        ));
    }
    Ok(Some(Args {
        root: root.into(),
        name,
        delete,
        silent,
    }))
}

enum Answer {
    Yes,
    No,
    All,
    Quit,
}

fn ask() -> io::Result<Answer> {
    loop {
        print!("  Move to Recycle Bin? [y]es / [N]o / [a]ll remaining / [q]uit: ");
        io::stdout().flush()?;
        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 {
            println!();
            return Ok(Answer::Quit); // end of input is never consent
        }
        match line.trim().to_ascii_lowercase().as_str() {
            "y" | "yes" => return Ok(Answer::Yes),
            "" | "n" | "no" => return Ok(Answer::No),
            "a" | "all" => return Ok(Answer::All),
            "q" | "quit" => return Ok(Answer::Quit),
            _ => println!("  Please answer y, n, a or q."),
        }
    }
}

fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let (mut value, mut unit) = (bytes as f64, 0);
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Re-checks the folder right before removal: it may have been deleted or
/// replaced by a link since the scan.
fn remove(path: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_dir() {
        return Err("no longer a regular folder".into());
    }
    // trash only ever recycles on Windows: where that is impossible (network
    // share, folder too big for the bin) it fails and leaves the folder alone.
    trash::delete(path).map_err(|e| match e {
        trash::Error::Os { description, .. } => description,
        other => other.to_string(),
    })
}

fn run(args: Args) -> Result<bool, String> {
    let root = std::path::absolute(&args.root)
        .map_err(|e| format!("invalid root '{}': {e}", args.root.display()))?;
    if !root.is_dir() {
        return Err(format!(
            "root folder '{}' does not exist or is not a folder",
            root.display()
        ));
    }

    let start = Instant::now();
    println!(
        "Scanning {} for '{}' using {} threads...",
        root.display(),
        args.name,
        rayon::current_num_threads()
    );
    let found = scan::find_folders(&root, &args.name);
    println!(
        "Found {} folder(s) in {:.1?}.",
        found.folders.len(),
        start.elapsed()
    );
    if found.unreadable > 0 {
        println!(
            "Warning: {} location(s) could not be read and were skipped.",
            found.unreadable
        );
    }
    if found.folders.is_empty() {
        return Ok(true);
    }

    let start = Instant::now();
    let reports = scan::measure_folders(found.folders);
    println!(
        "They hold {} file(s), {} (measured in {:.1?}).\n",
        reports.iter().map(|r| r.files).sum::<u64>(),
        human(reports.iter().map(|r| r.bytes).sum()),
        start.elapsed()
    );

    if !args.delete {
        for report in &reports {
            print!(
                "{}\n  {} file(s), {}",
                report.path.display(),
                report.files,
                human(report.bytes)
            );
            if report.unreadable > 0 {
                print!(", plus {} unreadable item(s)", report.unreadable);
            }
            println!();
        }
        println!(
            "\nNothing was removed. Deleting these {} folder(s) would free {}.",
            reports.len(),
            human(reports.iter().map(|r| r.bytes).sum())
        );
        println!("Run again with -D to move them to the Recycle Bin.");
        return Ok(true);
    }

    let mut ask_each = !args.silent;
    let (mut removed, mut skipped, mut failed, mut freed) = (0, 0, 0, 0);

    for (i, report) in reports.iter().enumerate() {
        println!("[{}/{}] {}", i + 1, reports.len(), report.path.display());
        print!("  {} file(s), {}", report.files, human(report.bytes));
        if report.unreadable > 0 {
            print!(", plus {} unreadable item(s)", report.unreadable);
        }
        println!();

        if ask_each {
            match ask().map_err(|e| format!("cannot read answer: {e}"))? {
                Answer::Yes => {}
                Answer::All => ask_each = false,
                Answer::No => {
                    skipped += 1;
                    continue;
                }
                Answer::Quit => {
                    skipped += reports.len() - i;
                    break;
                }
            }
        }
        match remove(&report.path) {
            Ok(()) => {
                removed += 1;
                freed += report.bytes;
                println!("  Moved to Recycle Bin.");
            }
            Err(e) => {
                failed += 1;
                eprintln!("  FAILED: {e}");
            }
        }
    }

    println!(
        "\nDone: {removed} recycled ({}), {skipped} skipped, {failed} failed.",
        human(freed)
    );
    Ok(failed == 0)
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args_os().skip(1)) {
        Ok(Some(args)) => args,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("Error: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(args) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Option<Args>, String> {
        parse_args(args.iter().map(OsString::from))
    }

    #[test]
    fn silent_flag_any_case_any_position() {
        for args in [["-S", "r", "n"], ["r", "-s", "n"], ["r", "n", "-S"]] {
            assert!(parse(&args).unwrap().unwrap().silent);
        }
        assert!(!parse(&["r", "n"]).unwrap().unwrap().silent);
    }

    #[test]
    fn nothing_deleted_without_delete_flag() {
        assert!(!parse(&["r", "n"]).unwrap().unwrap().delete);
        assert!(!parse(&["r", "n", "-S"]).unwrap().unwrap().delete);
        for args in [["-D", "r", "n"], ["r", "-d", "n"], ["r", "n", "-D"]] {
            assert!(parse(&args).unwrap().unwrap().delete);
        }
    }

    #[test]
    fn rejects_bad_arguments() {
        for args in [
            &["r"][..],
            &["r", "n", "x"],
            &["r", "n", "-x"],
            &["r", ".."],
            &["r", ""],
            &["r", "a\\b"],
            &["r", "*"],
            &["C:\\My Dir\" n -S"],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
    }
}
