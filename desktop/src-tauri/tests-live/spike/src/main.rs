//! One question each, in its own thread with a time limit, so that one failure never ends the run. The answers go to
//! $OUT/results.md, a line for each question: yes, no or "error: …", then what was seen.
#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod win;

#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
mod report {
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    pub type Answer = Result<String, String>;

    pub fn out() -> PathBuf {
        PathBuf::from(std::env::var("OUT").expect("OUT is the folder for the answers"))
    }

    pub fn line(text: &str) {
        println!("{text}");
        let mut f = std::fs::File::options().create(true).append(true).open(out().join("results.md")).expect("results.md");
        writeln!(f, "{text}").expect("results.md");
    }

    pub fn heading(text: &str) {
        line(&format!("\n### {text}\n\n| Question | Answer |\n|---|---|"));
    }

    pub fn ask(question: &str, f: impl FnOnce() -> Answer + Send + 'static) {
        ask_for(10, question, f)
    }

    pub fn ask_for(seconds: u64, question: &str, f: impl FnOnce() -> Answer + Send + 'static) {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
            let _ = tx.send(r.unwrap_or_else(|_| Err("the question crashed".into())));
        });
        let a = match rx.recv_timeout(Duration::from_secs(seconds)) {
            Ok(Ok(a)) => a,
            Ok(Err(e)) => format!("error: {e}"),
            Err(_) => format!("error: no answer within {seconds} s"),
        };
        line(&format!("| {} | {} |", question.replace('|', "/"), a.replace('|', "/").replace(['\r', '\n'], " ")));
    }

    pub fn yes_no(b: bool) -> &'static str {
        if b { "yes" } else { "no" }
    }
}

fn main() {
    #[cfg(windows)]
    win::main();
    #[cfg(target_os = "linux")]
    linux::main();
}
