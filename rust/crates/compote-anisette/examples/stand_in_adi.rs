//! Not an example: programs that aren't a good compote-adi, for the tests of src/adi.rs. The name
//! of the file it is copied to says which one.

use std::io::{Read, Write};
use std::time::Duration;

fn main() {
    let name = std::env::current_exe().unwrap();
    let say = |text: &str| {
        print!("{text}");
        std::io::stdout().flush().unwrap();
    };
    let sleep = || std::thread::sleep(Duration::from_secs(60));
    match name.file_stem().unwrap().to_str().unwrap() {
        "old" => say("compote-adi 0 v0.1.0\n"),
        "other" => say("hello\n"),
        "broken" => {
            eprintln!("first line\nno library libsomething\n");
            std::process::exit(127);
        }
        "silent" => sleep(),
        // Greets, and never reads: a large request fills the pipe.
        "deaf" => {
            say("compote-adi 1 v0.2.0\n");
            sleep();
        }
        "stops" => {
            say("compote-adi 1 v0.2.0\n");
            let _ = std::io::stdin().read(&mut [0; 4]);
            eprintln!("out of memory");
        }
        // Says how it was started, as its version.
        "arguments" => {
            let secrets = std::env::args().skip(1).count();
            say(&format!("compote-adi 1 {secrets}-arguments\n"));
        }
        name => panic!("no stand-in is named {name}"),
    }
}
