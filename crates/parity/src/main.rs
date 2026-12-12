//! 동등성 틀: 같은 입력을 파이썬 참조 코드와 Rust 코드에 넣어 결과를 바이트로 견준다.
//!
//! 쓰는 법(Cargo 작업 공간 루트에서):
//!
//! ```text
//! cargo run -p parity -j 1 -- [묶음…] [--seed N] [--count N] [--update-golden]
//!                             [--python 실행파일] [--python-arg 인자]… [--timeout 초]
//!                             [--repo 저장소] [--work 임시폴더]
//! ```
//!
//! 묶음은 `text`, `decimal`, `estimate-sheet`, `xlsx`, `xlsx-sheet`, `ledger`, `quote`이며 적지 않으면 모두 돈다.
//! 독립 확인 기준은 파이썬 참조 코드 자체와 그 기존 시험 묶음이다: `estimate-sheet`는 먼저 기존 unittest
//! 241개를 그대로 돌려 통과를 확인하고, 그 시험들이 한 호출을 받아 적어 Rust에 다시 넣는다.
//! 끝 코드는 모두 같으면 0, 다른 것이 있으면 1, 틀을 돌리지 못했으면 2다.
//!
//! `--update-golden`은 지금 파이썬 결과를 각 크레이트의 `tests/golden/`에 써서, `cargo test`가
//! 파이썬 없이도 같은 건을 다시 견줄 수 있게 한다.

mod apply_decimal;
mod apply_sheet;
mod apply_text;
mod compare;
mod gen_sheet;
mod gen_small;
#[path = "../../../parity/ledger_case.rs"]
mod ledger_case;
mod python;
#[path = "../../../parity/quote_case.rs"]
mod quote_case;
mod rng;
mod suite_ledger;
mod suite_quote;
mod suite_sheet;
mod suite_small;
mod suite_xlsx;
#[path = "../../../parity/xlsx_case.rs"]
mod xlsx_case;
#[path = "../../../parity/xlsx_reader_case.rs"]
mod xlsx_reader_case;
#[path = "../../../parity/xlsx_sheet_case.rs"]
mod xlsx_sheet_case;

use compare::{Tally, sync_golden};
use python::Python;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

const USAGE: &str = "쓰는 법: parity [text|decimal|estimate-sheet|xlsx|xlsx-sheet|ledger|quote]… [--seed N] [--count N] [--update-golden] \
[--python 실행파일] [--python-arg 인자]… [--timeout 초] [--repo 저장소] [--work 임시폴더]";

/// 한 번 실행의 설정.
#[derive(Debug)]
pub struct Options {
    /// 저장소 뿌리(파이썬 참조 패키지가 있는 곳).
    pub repo: PathBuf,
    /// 임시 파일을 두는 폴더.
    pub work: PathBuf,
    /// 파이썬 실행 방법.
    pub python: Python,
    /// 합성 입력의 씨앗.
    pub seed: u64,
    /// 묶음마다 만드는 합성 입력 수.
    pub count: usize,
    /// 골든 파일을 지금 파이썬 결과로 다시 쓸지.
    pub update_golden: bool,
    /// 돌릴 묶음 이름들.
    pub suites: Vec<String>,
}

impl Options {
    fn workspace(&self) -> PathBuf {
        let nested = self.repo.join("rust");
        if !self.repo.join("crates/parity/Cargo.toml").is_file()
            && nested.join("crates/parity/Cargo.toml").is_file()
        {
            nested
        } else {
            self.repo.clone()
        }
    }

    /// 파이썬 쪽 드라이버의 경로.
    #[must_use]
    pub fn script(&self, name: &str) -> PathBuf {
        self.workspace().join("parity").join("py").join(name)
    }

    /// 파이썬 참조 패키지(견적 해석기) 폴더.
    #[must_use]
    pub fn package(&self) -> PathBuf {
        self.repo.join("parts_estimate_sheet_20261015")
    }

    /// 크레이트의 골든 파일 경로.
    #[must_use]
    pub fn golden(&self, crate_name: &str, file: &str) -> PathBuf {
        self.workspace()
            .join("crates")
            .join(crate_name)
            .join("tests")
            .join("golden")
            .join(file)
    }

    /// 사람이 손으로 더한 입력 파일들이 있는 폴더.
    #[must_use]
    pub fn cases(&self, suite: &str) -> PathBuf {
        self.workspace().join("parity").join("cases").join(suite)
    }
}

/// 묶음 하나의 결과.
pub struct Outcome {
    name: &'static str,
    lines: Vec<String>,
    ok: bool,
}

impl Outcome {
    /// 빈 결과.
    #[must_use]
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            lines: Vec::new(),
            ok: true,
        }
    }

    /// 보고 줄을 더한다.
    pub fn line(&mut self, text: String) {
        self.lines.push(text);
    }

    /// 실패로 표시하고 까닭을 적는다.
    pub fn fail(&mut self, text: String) {
        self.ok = false;
        self.lines.push(format!("실패: {text}"));
    }

    /// 견준 결과를 반영한다: 다른 건이 있으면 실패이고 보기를 적는다.
    pub fn absorb(&mut self, tally: &Tally) {
        if tally.different() > 0 {
            self.ok = false;
            for example in &tally.examples {
                self.lines.push(format!("    다름 — {example}"));
            }
        }
    }

    /// 골든 파일을 맞춘다. 다르고 갱신하지 않으면 실패다.
    ///
    /// # Errors
    /// 파일을 읽거나 쓰지 못하면 까닭을 돌려준다.
    pub fn golden(&mut self, path: &Path, fresh: &str, update: bool) -> Result<(), String> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if sync_golden(path, fresh, update)? {
            self.lines.push(format!(
                "  골든 {name}: 지금 파이썬 결과와 같음({}바이트)",
                fresh.len()
            ));
        } else {
            self.fail(format!(
                "골든 {name}이 지금 파이썬 결과와 다름 — 뜻한 변화면 --update-golden으로 다시 쓴다"
            ));
        }
        Ok(())
    }
}

fn workspace_root() -> &'static Path {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    crate_dir.ancestors().nth(2).unwrap_or(crate_dir)
}

fn default_repo() -> PathBuf {
    let root = workspace_root();
    if let Some(parent) = root.parent()
        && root.ends_with("rust")
        && parent.join("parts_estimate_sheet_20261015").is_dir()
    {
        return parent.to_owned();
    }
    root.to_owned()
}

/// 임시 파일을 두는 기본 폴더: 빌드 결과 폴더(`CARGO_TARGET_DIR`)가 정해져 있으면 그 안,
/// 아니면 작업 공간의 `parity/.work`(git이 무시한다).
fn default_work() -> PathBuf {
    match std::env::var_os("CARGO_TARGET_DIR") {
        Some(target) => PathBuf::from(target).join("parity-work"),
        None => workspace_root().join("parity/.work"),
    }
}

fn parse_args(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut options = Options {
        work: default_work(),
        repo: default_repo(),
        python: Python {
            program: "py".to_owned(),
            leading: vec!["-3.13".to_owned()],
            timeout: Duration::from_secs(900),
            child_deadline: None,
        },
        seed: 20_261_121,
        count: 3000,
        update_golden: false,
        suites: Vec::new(),
    };
    let mut python_given = false;
    let mut args = args;
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} 뒤에 값이 없음"));
        match arg.as_str() {
            "text" | "decimal" | "estimate-sheet" | "xlsx" | "xlsx-sheet" | "ledger" | "quote" => {
                options.suites.push(arg)
            }
            "all" => {}
            "--update-golden" => options.update_golden = true,
            "--seed" => {
                options.seed = value("--seed")?
                    .parse()
                    .map_err(|e| format!("--seed: {e}"))?
            }
            "--count" => {
                options.count = value("--count")?
                    .parse()
                    .map_err(|e| format!("--count: {e}"))?
            }
            "--timeout" => {
                let seconds: u64 = value("--timeout")?
                    .parse()
                    .map_err(|e| format!("--timeout: {e}"))?;
                options.python.timeout = Duration::from_secs(seconds);
            }
            "--python" => {
                options.python.program = value("--python")?;
                if !python_given {
                    options.python.leading.clear();
                    python_given = true;
                }
            }
            "--python-arg" => {
                if !python_given {
                    options.python.leading.clear();
                    python_given = true;
                }
                options.python.leading.push(value("--python-arg")?);
            }
            "--repo" => options.repo = PathBuf::from(value("--repo")?),
            "--work" => options.work = PathBuf::from(value("--work")?),
            other => return Err(format!("모르는 인자 {other}")),
        }
    }
    if options.suites.is_empty() {
        options.suites = [
            "text",
            "decimal",
            "estimate-sheet",
            "xlsx",
            "xlsx-sheet",
            "ledger",
            "quote",
        ]
        .map(str::to_owned)
        .to_vec();
    }
    Ok(options)
}

/// 같은 작업 폴더를 지정한 실행도 서로의 입력과 출력을 열지 않게 한다.
fn create_run_dir(root: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    for attempt in 0..32 {
        let path = root.join(format!("run-{}-{stamp}-{attempt}", std::process::id()));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("{}: {error}", path.display())),
        }
    }
    Err(format!("새 실행 폴더를 만들 수 없음: {}", root.display()))
}

fn run(mut options: Options) -> Result<bool, String> {
    options.work = create_run_dir(&options.work)?;
    options.python = options.python.resolved(&options.work)?;
    println!(
        "동등성 틀 — 저장소 {} / 파이썬 {}",
        options.repo.display(),
        options.python.program
    );
    println!(
        "씨앗 {}, 묶음마다 합성 입력 {}건, 임시 폴더 {}",
        options.seed,
        options.count,
        options.work.display()
    );
    let mut all_ok = true;
    for suite in &options.suites {
        let outcome = match suite.as_str() {
            "text" => suite_small::text(&options)?,
            "decimal" => suite_small::decimal(&options)?,
            "estimate-sheet" => suite_sheet::run(&options)?,
            "xlsx" => suite_xlsx::run(&options, false)?,
            "xlsx-sheet" => suite_xlsx::run(&options, true)?,
            "ledger" => suite_ledger::run(&options)?,
            "quote" => suite_quote::run(&options)?,
            other => return Err(format!("모르는 묶음 {other}")),
        };
        println!(
            "\n[{}] {}",
            outcome.name,
            if outcome.ok {
                "같음"
            } else {
                "다름 또는 실패"
            }
        );
        for line in &outcome.lines {
            println!("  {line}");
        }
        all_ok &= outcome.ok;
    }
    println!(
        "\n결과: {}",
        if all_ok {
            "모든 묶음이 파이썬 참조와 같음"
        } else {
            "다른 것이 있음"
        }
    );
    Ok(all_ok)
}

fn main() -> ExitCode {
    let options = match parse_args(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(options) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(message) => {
            eprintln!("동등성 틀을 돌리지 못함: {message}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::python::Finished;

    fn parse(args: &[&str]) -> Result<Options, String> {
        parse_args(args.iter().map(|arg| (*arg).to_owned()))
    }

    #[test]
    fn defaults_run_every_suite() {
        let options = parse(&[]).unwrap();
        assert_eq!(
            options.suites,
            [
                "text",
                "decimal",
                "estimate-sheet",
                "xlsx",
                "xlsx-sheet",
                "ledger",
                "quote"
            ]
        );
        assert_eq!(options.python.program, "py");
        assert_eq!(options.python.leading, ["-3.13"]);
        assert!(!options.update_golden);
        assert!(options.script("_deadline.py").is_file());
        assert!(options.cases("xlsx").ends_with("parity/cases/xlsx"));
        assert!(
            options
                .golden("pytext", "a")
                .ends_with("crates/pytext/tests/golden/a")
        );
    }

    #[test]
    fn arguments_override_defaults() {
        let options = parse(&[
            "decimal",
            "--seed",
            "7",
            "--count",
            "10",
            "--update-golden",
            "--python",
            "python3",
            "--python-arg",
            "-I",
            "--timeout",
            "5",
        ])
        .unwrap();
        assert_eq!(options.suites, ["decimal"]);
        assert_eq!(
            (options.seed, options.count, options.update_golden),
            (7, 10, true)
        );
        assert_eq!(options.python.program, "python3");
        assert_eq!(options.python.leading, ["-I"]);
        assert_eq!(options.python.timeout, Duration::from_secs(5));
    }

    /// 진짜 자식 프로세스를 띄워 수명을 본다: 스스로 끝남, 0이 아닌 종료, 제한시간에 끄기(끈 뒤 정말
    /// 멎었는지), 요약 줄이 없을 때, 부모가 끄지 않아도 마감에 스스로 끝남, 띄우기 실패.
    /// 작업 폴더 이름에 한글과 빈칸을 넣어 경로 처리도 같이 본다.
    /// 파이썬 3.13이 있어야 한다(이 틀 자체의 전제다. 없으면 건너뛰지 않고 실패한다).
    #[test]
    fn real_child_lifetime() {
        let mut options = parse(&[]).unwrap();
        if let Some(program) = std::env::var_os("PARITY_TEST_PYTHON") {
            options.python.program = program
                .into_string()
                .expect("파이썬 경로가 유니코드여야 함");
            options.python.leading.clear();
        }
        let work = create_run_dir(&options.work.join("자식 시험 child test")).unwrap();
        let python = options
            .python
            .resolved(&work)
            .expect("파이썬 3.13을 찾지 못했다");
        assert!(!python::is_launcher(&python.program), "{}", python.program);
        assert!(python.leading.is_empty(), "{:?}", python.leading);
        let mut isolated = options.python.clone();
        isolated.leading.push("-I".to_owned());
        let isolated = isolated.resolved(&work).unwrap();
        assert_eq!(isolated.leading, ["-I"]);
        let flags = work.join("flags.py");
        std::fs::write(&flags, "import sys\nprint(sys.flags.isolated)\n").unwrap();
        let actual = isolated.summary(&flags, &[], &work.join("flags")).unwrap();
        assert_eq!(actual, serde_json::json!(1));

        let script = work.join("tick.py");
        // 주어진 초 동안 20ms마다 박자 파일을 고쳐 쓰고, 끝나면 done을 찍고 주어진 코드로 끝난다.
        let source = "import sys, time\n\
            path, seconds, code = sys.argv[1], float(sys.argv[2]), int(sys.argv[3])\n\
            end = time.monotonic() + seconds\n\
            beat = 0\n\
            while time.monotonic() < end:\n\
            \x20   beat += 1\n\
            \x20   open(path, 'w').write(str(beat))\n\
            \x20   time.sleep(0.02)\n\
            print('done')\n\
            sys.exit(code)\n";
        std::fs::write(&script, source).unwrap();
        let beat = work.join("beat.txt");
        let run = |python: &Python, seconds: &str, code: &str| {
            python.run(
                &script,
                &[beat.as_path(), Path::new(seconds), Path::new(code)],
                &work.join("tick"),
            )
        };

        // 스스로 끝남
        match run(&python, "0.2", "0").unwrap() {
            Finished::Exited {
                code: Some(0),
                stdout,
            } => assert_eq!(stdout.trim(), "done"),
            other => panic!("{other:?}"),
        }
        // 0이 아닌 종료 코드가 그대로 보인다
        assert!(matches!(
            run(&python, "0.1", "3").unwrap(),
            Finished::Exited { code: Some(3), .. }
        ));
        // 요약 JSON이 없으면 summary는 실패로 알린다
        let failure = python
            .summary(
                &script,
                &[beat.as_path(), Path::new("0"), Path::new("0")],
                &work.join("tick"),
            )
            .unwrap_err();
        assert!(failure.contains("tick.py"), "{failure}");

        // 제한시간을 넘기면 끄고, 끈 뒤에는 박자가 더 뛰지 않는다
        let hasty = Python {
            timeout: Duration::from_secs(1),
            ..python.clone()
        };
        let started = std::time::Instant::now();
        assert!(matches!(
            run(&hasty, "120", "0").unwrap(),
            Finished::TimedOut
        ));
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "{:?}",
            started.elapsed()
        );
        let first = std::fs::read_to_string(&beat).unwrap_or_default();
        std::thread::sleep(Duration::from_millis(400));
        let second = std::fs::read_to_string(&beat).unwrap_or_default();
        assert_eq!(first, second, "끈 뒤에도 자식이 돌고 있다");

        // 부모가 끄지 않아도(부모가 죽은 경우를 대신한다) 드라이버의 마감 시계가 자식을 끝낸다
        let sleeper = work.join("sleeper.py");
        let source = "import sys, time\n\
            sys.path.insert(0, sys.argv[1])\n\
            import _deadline\n\
            assert _deadline.arm() is not None\n\
            time.sleep(120)\n";
        std::fs::write(&sleeper, source).unwrap();
        let patient = Python {
            timeout: Duration::from_secs(60),
            child_deadline: Some(Duration::from_secs(1)),
            ..python.clone()
        };
        let drivers = options.script("_deadline.py");
        let started = std::time::Instant::now();
        let finished = patient
            .run(
                &sleeper,
                &[drivers.parent().unwrap()],
                &work.join("sleeper"),
            )
            .unwrap();
        assert!(
            matches!(
                finished,
                Finished::Exited {
                    code: Some(124),
                    ..
                }
            ),
            "{finished:?}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "{:?}",
            started.elapsed()
        );

        // 런처가 해석기 경로를 내주지 않으면(여기서는 런처 이름만 닮은 없는 파일) 오류로 알린다
        let no_launcher = Python {
            program: work.join("py.exe").to_string_lossy().into_owned(),
            ..options.python.clone()
        };
        assert!(no_launcher.resolved(&work).is_err());

        // 없는 실행 파일은 오류로 알린다
        let missing = Python {
            program: "no-such-python-for-parity-test".to_owned(),
            ..python.clone()
        };
        assert!(run(&missing, "0", "0").is_err());
    }

    #[test]
    fn simultaneous_runs_keep_separate_files() {
        let root = default_work().join("공유 시험 폴더");
        let (left, right) = std::thread::scope(|scope| {
            let left = scope.spawn(|| create_run_dir(&root));
            let right = create_run_dir(&root).unwrap();
            (left.join().unwrap().unwrap(), right)
        });
        assert_ne!(left, right);
        std::fs::write(left.join("which_python.out"), b"left").unwrap();
        assert!(!right.join("which_python.out").exists());
    }

    #[test]
    fn bad_arguments_are_reported() {
        assert!(parse(&["--seed"]).unwrap_err().contains("--seed"));
        assert!(parse(&["--seed", "x"]).unwrap_err().contains("--seed"));
        assert!(
            parse(&["--timeout", "x"])
                .unwrap_err()
                .contains("--timeout")
        );
        assert!(parse(&["nope"]).unwrap_err().contains("nope"));
    }
}
