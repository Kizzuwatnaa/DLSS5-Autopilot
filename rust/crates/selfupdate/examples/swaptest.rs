//! Test only: this exe replaces itself with the file named in argv[1] the
//! way the window's update does (apply_and_restart), then exits.
fn main() {
    let new = std::env::args().nth(1).expect("new exe");
    if let Err(e) = dlss5_selfupdate::apply_and_restart(&new) {
        eprintln!("failed: {e:?}");
        std::process::exit(2);
    }
}
