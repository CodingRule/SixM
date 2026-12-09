//! A stand-in for a game runtime, used by `tests/runtime.rs` and built only for it.
//!
//! It takes the command line the launcher gives a real runtime, prints what
//! it was given and ends. It runs no game and contains nothing of one. What
//! it does next is read from `stand-in.txt` in the folder it is started in:
//! `hold` keeps it running, `exit=<code>` sets how it ends.

use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let orders = std::fs::read_to_string("stand-in.txt").unwrap_or_default();
    println!("stand-in: started with: {}", args.join(" "));
    println!(
        "stand-in: game folder {}",
        std::env::var("LARP_GAME_DIR").unwrap_or_else(|_| "(not set)".to_string())
    );
    println!(
        "stand-in: mods {}",
        if std::env::var_os("LARP_NO_MODS").is_some() {
            "off"
        } else {
            "on"
        }
    );
    eprintln!("stand-in: a line on the error stream");
    let _ = std::io::stdout().flush();
    if orders.lines().any(|line| line.trim() == "hold") {
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
    let code = orders
        .lines()
        .find_map(|line| line.trim().strip_prefix("exit="))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    std::process::exit(code);
}
