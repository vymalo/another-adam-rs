//! `harness = false`: libtest-mimic lists one trial per scenario and handles `--list`, `--exact`,
//! `--ignored` and `--nocapture` the way `cargo test` and `cargo nextest` expect.

use adam_scenarios::harness::{discover, features_dir, run_trial};
use libtest_mimic::{Arguments, Failed, Trial};

fn main() {
    let args = Arguments::from_args();
    let found = match discover(&features_dir()) {
        Ok(found) => found,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(101);
        }
    };
    let trials = found
        .into_iter()
        .filter(|f| f.runs_here())
        .map(|f| Trial::test(f.trial_name(), move || run_trial(&f).map_err(Failed::from)))
        .collect();
    libtest_mimic::run(&args, trials).exit();
}
