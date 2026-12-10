//! 파이썬 참조 쪽 드라이버를 자식 프로세스로 한 번 돌리고 끝을 기다린다.
//!
//! 자식의 주인은 이 프로세스다. 끝나는 길은 셋이다.
//!
//! 1. 자식이 일을 마치고 스스로 끝난다(입력 파일을 다 읽으면 끝나는 일괄 작업이다).
//! 2. 제한시간을 넘기면 이 프로세스가 직접 끄고 거둔다.
//! 3. 이 프로세스가 먼저 죽어도 드라이버의 마감이 오면 자식이 스스로 끝난다. 환경 변수
//!    `PARITY_DEADLINE_SECONDS`의 마감 시계(`rust/parity/py/_deadline.py`)를 걸고 돈다.
//!
//! 표준 출력·오류는 파이프가 아니라 파일로 받아서, 자식이 많이 써도 읽어 주기를 기다리며 서로 멎지 않는다.
//! 기다림의 판정(`wait_with_deadline`)은 프로세스와 시계를 trait로 받아 가짜로 시험한다.
//!
//! 한계: 런처(`py`)로 지정됐을 때 실제 해석기 경로를 알아내는 첫 실행(두 줄짜리 스크립트)만은 런처를
//! 거친다. 그 실행이 멎어서 끄게 되면 런처만 꺼지고 그 아래 해석기는 남을 수 있다.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// 자식이 끝났는지 다시 보는 간격.
const POLL: Duration = Duration::from_millis(50);
/// 끈 자식이 거둬지기를 기다리는 횟수(간격 `POLL`). 끄기는 바로 듣지만 끝없이 기다리지는 않는다.
const REAP_POLLS: u32 = 100;
/// 자식의 마감 시계를 이 프로세스의 제한시간보다 얼마나 늦게 둘지.
const DEADLINE_MARGIN: Duration = Duration::from_secs(10);

/// 파이썬 실행 방법.
#[derive(Clone, Debug)]
pub struct Python {
    /// 실행 파일(예: `py`, `C:\…\python.exe`).
    pub program: String,
    /// 스크립트 앞에 붙는 인자(예: `-3.13`).
    pub leading: Vec<String>,
    /// 한 번 실행의 제한시간. 넘기면 이 프로세스가 자식을 끈다.
    pub timeout: Duration,
    /// 자식이 스스로 끝나는 마감. 없으면 제한시간보다 조금 늦게 잡는다.
    pub child_deadline: Option<Duration>,
}

/// 자식 실행이 끝난 모습.
#[derive(Debug)]
pub enum Finished {
    /// 스스로 끝났다.
    Exited {
        /// 종료 코드. 신호로 죽었으면 없다.
        code: Option<i32>,
        /// 표준 출력 글.
        stdout: String,
    },
    /// 제한시간을 넘겨 껐다.
    TimedOut,
}

/// 기다림의 판정: 지금까지 흐른 시간이 제한을 넘었는가.
#[must_use]
pub fn expired(elapsed: Duration, limit: Duration) -> bool {
    elapsed >= limit
}

/// 자식 프로세스에서 기다림이 쓰는 것만 추린 것. 시험에서는 가짜로 바꾼다.
pub trait Process {
    /// 끝났으면 종료 코드(신호로 죽었으면 `None`)를 `Some`으로, 아직 돌면 `None`을 돌려준다.
    ///
    /// # Errors
    /// 상태를 볼 수 없으면 운영체제 오류.
    fn poll(&mut self) -> std::io::Result<Option<Option<i32>>>;
    /// 끈다. 이미 끝난 프로세스에도 안전하다.
    fn kill(&mut self);
    /// 끈 뒤 종료를 확인한다. 끝없이 기다리지 않는다.
    ///
    /// # Errors
    /// 상태를 읽지 못하거나 정해진 시간 안에 종료하지 않으면 오류다.
    fn reap(&mut self) -> std::io::Result<()>;
}

impl Process for Child {
    fn poll(&mut self) -> std::io::Result<Option<Option<i32>>> {
        Ok(self.try_wait()?.map(|status| status.code()))
    }

    fn kill(&mut self) {
        // 이미 끝났으면 오류가 나지만 할 일이 없다.
        let _ = Child::kill(self);
    }

    fn reap(&mut self) -> std::io::Result<()> {
        for _ in 0..REAP_POLLS {
            if self.try_wait()?.is_some() {
                return Ok(());
            }
            std::thread::sleep(POLL);
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "자식 종료를 확인하지 못함",
        ))
    }
}

/// 흐른 시간을 재고 잠깐 쉬는 시계. 시험에서는 가짜로 바꾼다.
pub trait Clock {
    /// 기다리기 시작한 뒤 흐른 시간.
    fn elapsed(&self) -> Duration;
    /// 잠깐 쉰다.
    fn pause(&mut self, duration: Duration);
}

struct SystemClock(Instant);

impl Clock for SystemClock {
    fn elapsed(&self) -> Duration {
        self.0.elapsed()
    }

    fn pause(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

/// 기다림이 끝난 모습.
#[derive(Debug, PartialEq, Eq)]
pub enum Waited {
    /// 스스로 끝났다(종료 코드, 신호로 죽었으면 없음).
    Exited(Option<i32>),
    /// 제한시간을 넘겨 끄고 거뒀다.
    TimedOut,
}

/// 자식이 끝나기를 제한시간까지 기다린다. 넘기거나 상태를 볼 수 없으면 끄고 거둔다.
///
/// # Errors
/// 자식의 상태를 볼 수 없으면(끄고 거둔 뒤) 까닭을 돌려준다.
pub fn wait_with_deadline(
    child: &mut impl Process,
    clock: &mut impl Clock,
    limit: Duration,
) -> Result<Waited, String> {
    loop {
        match child.poll() {
            Ok(Some(code)) => return Ok(Waited::Exited(code)),
            Ok(None) if expired(clock.elapsed(), limit) => {
                child.kill();
                child.reap().map_err(|e| format!("자식 정리 실패: {e}"))?;
                return Ok(Waited::TimedOut);
            }
            Ok(None) => clock.pause(POLL),
            Err(error) => {
                child.kill();
                child
                    .reap()
                    .map_err(|e| format!("자식 상태 조회 실패: {error}, 정리 실패: {e}"))?;
                return Err(format!("자식 프로세스의 상태를 볼 수 없음: {error}"));
            }
        }
    }
}

/// 실행 파일이 파이썬 런처(`py`, `py.exe`)인가.
#[must_use]
pub fn is_launcher(program: &str) -> bool {
    Path::new(program)
        .file_stem()
        .is_some_and(|stem| stem.eq_ignore_ascii_case("py"))
}

/// 런처만 알아듣는 판 고르기 인자인가(`-3.13`, `-3`, `-V:3.13` 등). 해석기에는 넘기면 안 된다.
#[must_use]
pub fn is_launcher_selector(argument: &str) -> bool {
    argument.starts_with("-V:")
        || argument
            .strip_prefix('-')
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

impl Python {
    /// 스크립트를 인자와 함께 돌린다. 표준 출력은 `log_stem.out`, 표준 오류는 `log_stem.err`에 남긴다.
    ///
    /// # Errors
    /// 파일을 만들지 못하거나 프로세스를 띄우지 못하거나 상태를 볼 수 없으면 까닭을 돌려준다.
    pub fn run(&self, script: &Path, args: &[&Path], log_stem: &Path) -> Result<Finished, String> {
        let out_path = with_suffix(log_stem, "out");
        let err_path = with_suffix(log_stem, "err");
        let stdout = File::create(&out_path).map_err(|e| format!("{}: {e}", out_path.display()))?;
        let stderr = File::create(&err_path).map_err(|e| format!("{}: {e}", err_path.display()))?;
        let deadline = self
            .child_deadline
            .unwrap_or(self.timeout.saturating_add(DEADLINE_MARGIN));
        let mut command = Command::new(&self.program);
        command
            .args(&self.leading)
            .args(["-B", "-X", "utf8"])
            .arg(script)
            .args(args)
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env(
                "PARITY_DEADLINE_SECONDS",
                deadline.as_secs_f64().to_string(),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr));
        let mut child = command
            .spawn()
            .map_err(|e| format!("파이썬을 띄우지 못함({}): {e}", self.program))?;
        let mut clock = SystemClock(Instant::now());
        match wait_with_deadline(&mut child, &mut clock, self.timeout)? {
            Waited::TimedOut => Ok(Finished::TimedOut),
            Waited::Exited(code) => {
                let stdout = std::fs::read_to_string(&out_path)
                    .map_err(|e| format!("{}: {e}", out_path.display()))?;
                Ok(Finished::Exited { code, stdout })
            }
        }
    }

    /// 드라이버를 돌리고, 종료 코드 0과 요약 JSON 한 줄을 요구한다.
    ///
    /// # Errors
    /// 제한시간 초과, 0이 아닌 종료, 요약을 읽을 수 없음.
    pub fn summary(
        &self,
        script: &Path,
        args: &[&Path],
        log_stem: &Path,
    ) -> Result<serde_json::Value, String> {
        let name = script
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let logs = with_suffix(log_stem, "err");
        match self.run(script, args, log_stem)? {
            Finished::TimedOut => Err(format!(
                "{name}: 제한시간 {}초를 넘겨 껐음",
                self.timeout.as_secs()
            )),
            Finished::Exited { code, stdout } => {
                let last = stdout.lines().next_back().unwrap_or("");
                let summary = serde_json::from_str(last);
                match (code, summary) {
                    (Some(0), Ok(summary)) => Ok(summary),
                    (code, _) => Err(format!(
                        "{name}: 종료 코드 {code:?}, 표준 출력 {last:?} (오류 기록 {})",
                        logs.display()
                    )),
                }
            }
        }
    }

    /// 런처(`py`)로 지정됐으면 실제 해석기 경로를 알아내 그것을 직접 띄우게 바꾼다. 그래야 제한시간에
    /// 끌 때 런처만 죽고 해석기가 남는 일이 없다. 런처가 아니면 그대로 돌려준다.
    /// 런처의 판 고르기 인자(`-3.13`)는 빼고, 나머지 인자(`-I` 등)는 해석기에 그대로 넘긴다.
    ///
    /// # Errors
    /// 런처를 돌리지 못하거나 해석기 경로를 받지 못하면 까닭을 돌려준다.
    pub fn resolved(&self, work: &Path) -> Result<Python, String> {
        if !is_launcher(&self.program) {
            return Ok(self.clone());
        }
        let script = work.join("which_python.py");
        std::fs::write(&script, "import sys\nprint(sys.executable)\n")
            .map_err(|e| format!("{}: {e}", script.display()))?;
        let probe = Python {
            timeout: Duration::from_secs(60),
            child_deadline: None,
            ..self.clone()
        };
        match probe.run(&script, &[], &work.join("which_python"))? {
            Finished::Exited {
                code: Some(0),
                stdout,
            } if !stdout.trim().is_empty() => Ok(Python {
                program: stdout.trim().to_owned(),
                leading: self
                    .leading
                    .iter()
                    .filter(|argument| !is_launcher_selector(argument))
                    .cloned()
                    .collect(),
                ..self.clone()
            }),
            other => Err(format!(
                "파이썬 해석기 경로를 알아내지 못함({} {:?}): {other:?}",
                self.program, self.leading
            )),
        }
    }
}

fn with_suffix(stem: &Path, extension: &str) -> PathBuf {
    let mut name = stem.as_os_str().to_owned();
    name.push(".");
    name.push(extension);
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 정해진 횟수만큼 「아직 돈다」고 답한 뒤 끝나는(또는 끝나지 않는, 또는 오류를 내는) 가짜 자식.
    #[derive(Default)]
    struct FakeProcess {
        polls: u32,
        exits_after: Option<u32>,
        fails_after: Option<u32>,
        killed: u32,
        reaped: u32,
        reap_fails: bool,
    }

    impl Process for FakeProcess {
        fn poll(&mut self) -> std::io::Result<Option<Option<i32>>> {
            self.polls += 1;
            if self.fails_after.is_some_and(|after| self.polls > after) {
                return Err(std::io::Error::other("handle lost"));
            }
            Ok(self
                .exits_after
                .filter(|after| self.polls > *after)
                .map(|_| Some(7)))
        }

        fn kill(&mut self) {
            self.killed += 1;
        }

        fn reap(&mut self) -> std::io::Result<()> {
            self.reaped += 1;
            if self.reap_fails {
                return Err(std::io::Error::other("still running"));
            }
            Ok(())
        }
    }

    /// 쉴 때마다 그만큼 시간이 흐르는 가짜 시계.
    #[derive(Default)]
    struct FakeClock {
        now: Duration,
        pauses: u32,
    }

    impl Clock for FakeClock {
        fn elapsed(&self) -> Duration {
            self.now
        }

        fn pause(&mut self, duration: Duration) {
            self.now += duration;
            self.pauses += 1;
        }
    }

    #[test]
    fn expiry_boundaries() {
        let limit = Duration::from_secs(10);
        assert!(!expired(Duration::ZERO, limit));
        assert!(!expired(Duration::from_millis(9_999), limit));
        assert!(expired(limit, limit));
        assert!(expired(Duration::from_secs(11), limit));
        assert!(expired(Duration::ZERO, Duration::ZERO));
    }

    #[test]
    fn child_that_exits_is_not_killed() {
        let mut child = FakeProcess {
            exits_after: Some(3),
            ..FakeProcess::default()
        };
        let mut clock = FakeClock::default();
        let waited = wait_with_deadline(&mut child, &mut clock, Duration::from_secs(1));
        assert_eq!(waited, Ok(Waited::Exited(Some(7))));
        assert_eq!((child.polls, child.killed, child.reaped), (4, 0, 0));
        assert_eq!(clock.pauses, 3);
    }

    #[test]
    fn child_that_never_exits_is_killed_and_reaped_once_at_the_limit() {
        let mut child = FakeProcess::default();
        let mut clock = FakeClock::default();
        let waited = wait_with_deadline(&mut child, &mut clock, Duration::from_millis(500));
        assert_eq!(waited, Ok(Waited::TimedOut));
        assert_eq!((child.killed, child.reaped), (1, 1));
        // 50ms씩 열 번 쉬면 500ms: 그때 처음으로 제한을 넘는다.
        assert_eq!(clock.pauses, 10);
        assert_eq!(clock.now, Duration::from_millis(500));
    }

    #[test]
    fn a_child_without_confirmed_exit_reports_cleanup_failure() {
        let mut child = FakeProcess {
            reap_fails: true,
            ..FakeProcess::default()
        };
        let error =
            wait_with_deadline(&mut child, &mut FakeClock::default(), Duration::ZERO).unwrap_err();
        assert!(error.contains("still running"));
        assert_eq!((child.killed, child.reaped), (1, 1));
    }

    #[test]
    fn zero_limit_kills_at_once_unless_already_exited() {
        let mut running = FakeProcess::default();
        let mut clock = FakeClock::default();
        assert_eq!(
            wait_with_deadline(&mut running, &mut clock, Duration::ZERO),
            Ok(Waited::TimedOut)
        );
        assert_eq!(clock.pauses, 0);
        let mut done = FakeProcess {
            exits_after: Some(0),
            ..FakeProcess::default()
        };
        assert_eq!(
            wait_with_deadline(&mut done, &mut clock, Duration::ZERO),
            Ok(Waited::Exited(Some(7)))
        );
        assert_eq!(done.killed, 0);
    }

    #[test]
    fn poll_failure_kills_and_reaps_before_reporting() {
        let mut child = FakeProcess {
            fails_after: Some(2),
            ..FakeProcess::default()
        };
        let mut clock = FakeClock::default();
        let error =
            wait_with_deadline(&mut child, &mut clock, Duration::from_secs(60)).unwrap_err();
        assert!(error.contains("handle lost"), "{error}");
        assert_eq!((child.killed, child.reaped), (1, 1));
    }

    #[test]
    fn launcher_and_its_selectors() {
        for program in ["py", "py.exe", "PY.EXE", r"C:\Windows\py.exe"] {
            assert!(is_launcher(program), "{program}");
        }
        for program in ["python", "python3", r"C:\Python313\python.exe", "pypy3", ""] {
            assert!(!is_launcher(program), "{program}");
        }
        for argument in ["-3.13", "-3", "-2", "-V:3.13", "-0"] {
            assert!(is_launcher_selector(argument), "{argument}");
        }
        for argument in ["-I", "-X", "utf8", "-B", "", "-"] {
            assert!(!is_launcher_selector(argument), "{argument}");
        }
    }

    #[test]
    fn non_launcher_is_used_as_given() {
        let python = Python {
            program: "python3".to_owned(),
            leading: vec!["-I".to_owned()],
            timeout: Duration::from_secs(5),
            child_deadline: None,
        };
        let resolved = python.resolved(Path::new("unused")).unwrap();
        assert_eq!(resolved.program, "python3");
        assert_eq!(resolved.leading, ["-I"]);
    }

    #[test]
    fn suffix_keeps_dots_in_the_stem() {
        assert_eq!(
            with_suffix(Path::new("work/run.1"), "err"),
            PathBuf::from("work/run.1.err")
        );
    }
}
