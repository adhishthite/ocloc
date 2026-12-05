fn main() {
    if let Err(err) = ocloc::run() {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}
