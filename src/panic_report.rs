use std::backtrace::Backtrace;
use std::io::{self, Write};
use std::panic::{self, PanicHookInfo};
use std::path::{Path, PathBuf};

pub fn install(directory: PathBuf) {
    let previous_hook = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        if let Err(error) = write_report(&directory, info) {
            let _ = writeln!(
                io::stderr(),
                "Could not write Boar Note panic report: {error}"
            );
        }
        previous_hook(info);
    }));
}

fn write_report(directory: &Path, info: &PanicHookInfo<'_>) -> io::Result<()> {
    std::fs::create_dir_all(directory)?;
    let timestamp = chrono::Utc::now();
    let mut report = tempfile::Builder::new()
        .prefix(&format!("boar-{}-", timestamp.format("%Y%m%dT%H%M%SZ")))
        .suffix(".log")
        .tempfile_in(directory)?;
    let thread = std::thread::current();
    writeln!(
        report,
        "Boar Note {} (debug, {} {})\nTime: {}\nPID: {}\nThread: {}\n{}\n\nBacktrace:\n{}",
        crate::model::VERSION,
        std::env::consts::OS,
        std::env::consts::ARCH,
        timestamp.to_rfc3339(),
        std::process::id(),
        thread.name().unwrap_or("<unnamed>"),
        info,
        Backtrace::force_capture(),
    )?;
    report.keep().map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn writes_a_report_before_an_uncaught_panic_exits() {
        const CHILD_DIRECTORY: &str = "BOARNOTE_TEST_PANIC_REPORT_DIR";
        const MESSAGE: &str = "Boar Note test panic";
        if let Some(directory) = std::env::var_os(CHILD_DIRECTORY) {
            super::install(directory.into());
            panic!("{MESSAGE}");
        }

        let directory = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "panic_report::tests::writes_a_report_before_an_uncaught_panic_exits",
                "--nocapture",
            ])
            .env(CHILD_DIRECTORY, directory.path())
            .env("RUST_BACKTRACE", "0")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(101));
        assert!(String::from_utf8_lossy(&output.stderr).contains(MESSAGE));
        let reports: Vec<_> = std::fs::read_dir(directory.path()).unwrap().collect();
        assert_eq!(reports.len(), 1);
        let report = std::fs::read_to_string(reports[0].as_ref().unwrap().path()).unwrap();
        assert!(report.contains(MESSAGE));
        assert!(report.contains("panic_report.rs:"));
        assert!(report.contains("Backtrace:"));
        assert!(report.contains("panic_report::write_report"));
    }
}
