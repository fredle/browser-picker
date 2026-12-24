//! A stand-in browser for the tests: writes the arguments it was given, one
//! per line, to `<its own name>.args` and ends.
#![windows_subsystem = "windows"]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let exe = std::env::current_exe().unwrap();
    let temp = exe.with_extension("tmp");
    std::fs::write(&temp, args.join("\n")).unwrap();
    std::fs::rename(temp, exe.with_extension("args")).unwrap();
}
