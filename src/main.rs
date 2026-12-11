mod csv_io;
mod engine;
mod transaction;

use std::error::Error;
use std::ffi::OsString;
use std::fs::File;
use std::path::Path;
use std::{env, io, process};

use engine::Engine;

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<OsString> = env::args_os().collect();
    if args.len() != 2 {
        return Err("usage: payments-engine <transactions.csv>".into());
    }
    let path = Path::new(&args[1]);
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;

    let mut engine = Engine::default();
    for item in csv_io::read(file)? {
        match item? {
            Ok(tx) => {
                if let Err(e) = engine.process(tx) {
                    eprintln!("rejected: {e}");
                }
            }
            Err(e) => eprintln!("bad row: {e}"),
        }
    }

    csv_io::write(io::stdout(), engine.accounts())
}
