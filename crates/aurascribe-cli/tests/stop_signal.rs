#![cfg(unix)]

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const SIGNALS: [(&str, i32); 3] = [("TERM", 143), ("INT", 130), ("HUP", 129)];

/// Runs AuraScribe with stand-ins for FFmpeg and ffprobe. One of them never finishes.
struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new(stuck: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["bin", "pids", "tmp", "work"] {
            std::fs::create_dir(dir.path().join(folder)).unwrap();
        }
        for tool in ["ffmpeg", "ffprobe"] {
            let path = dir.path().join("bin").join(tool);
            let action = if tool == stuck {
                "echo > \"$PIDS/$$\"\nexec sleep 600"
            } else {
                "exit 1"
            };
            std::fs::write(&path, format!("#!/bin/sh\n{action}\n")).unwrap();
            std::fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).unwrap();
        }
        std::fs::write(dir.path().join("work/a.wav"), "audio").unwrap();
        Self { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        let path = std::env::var("PATH").unwrap();
        command
            .current_dir(self.path("work"))
            .env("PATH", format!("{}:{path}", self.path("bin").display()))
            .env("PIDS", self.path("pids"))
            .env("TMPDIR", self.path("tmp"))
            .env("GEMINI_API_KEY", "placeholder")
            .env("AURASCRIBE_ALLOW_PRIVATE_HOSTS", "1")
            .env("NO_PROXY", "127.0.0.1")
            .env_remove("AURASCRIBE_MCP_ROOT")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        command
    }

    fn count(&self, folder: &str) -> usize {
        std::fs::read_dir(self.path(folder)).unwrap().count()
    }

    fn running(&self) -> usize {
        std::fs::read_dir(self.path("pids"))
            .unwrap()
            .filter(|file| {
                let pid = file.as_ref().unwrap().file_name();
                kill("0", pid.to_str().unwrap())
            })
            .count()
    }

    fn assert_clean(&self) {
        assert_eq!(self.running(), 0, "media programs still running");
        assert_eq!(self.count("tmp"), 0, "working folders left");
        assert_eq!(self.count("work"), 1, "partial output left");
    }
}

fn kill(signal: &str, pid: &str) -> bool {
    Command::new("kill")
        .args(["-s", signal, pid])
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success()
}

fn stop(child: &mut Child, signal: &str) -> Option<i32> {
    assert!(kill(signal, &child.id().to_string()));
    child.wait().unwrap().code()
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn call(id: usize, save_audio: bool) -> Value {
    let arguments = json!({"input":"a.wav", "out":"-", "save_audio":save_audio});
    json!({"jsonrpc":"2.0", "id":id, "method":"tools/call",
        "params":{"name":"transcribe_media", "arguments":arguments}})
}

#[test]
fn a_stopped_download_removes_its_private_working_folder() {
    for (signal, code) in SIGNALS {
        let fixture = Fixture::new("");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/a.mp3", listener.local_addr().unwrap());
        let mut child = fixture
            .command(env!("CARGO_BIN_EXE_aurascribe"))
            .args(["transcribe", &url, "--out", "-"])
            .spawn()
            .unwrap();
        // Hold the request open. The download cannot finish.
        let (mut stream, _) = listener.accept().unwrap();
        assert!(stream.read(&mut [0; 2048]).unwrap() > 0);
        let folder = std::fs::read_dir(fixture.path("tmp"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        let mode = folder.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        assert_eq!(stop(&mut child, signal), Some(code));
        fixture.assert_clean();
    }
}

#[test]
fn a_signal_stops_media_programs_and_removes_their_folders() {
    for stuck in ["ffmpeg", "ffprobe"] {
        for (signal, code) in SIGNALS {
            let fixture = Fixture::new(stuck);
            let mut child = fixture
                .command(env!("CARGO_BIN_EXE_aurascribe"))
                .args(["transcribe", "a.wav", "--out", "-"])
                .spawn()
                .unwrap();
            wait_for(stuck, || fixture.running() == 1);
            assert_eq!(fixture.count("tmp"), 1);
            assert_eq!(stop(&mut child, signal), Some(code));
            fixture.assert_clean();

            let fixture = Fixture::new(stuck);
            let mut server = fixture
                .command(env!("CARGO_BIN_EXE_aurascribe"))
                .arg("mcp")
                .spawn()
                .unwrap();
            let mut input = server.stdin.take().unwrap();
            for id in 1..=8 {
                writeln!(input, "{}", call(id, false)).unwrap();
            }
            wait_for(stuck, || fixture.running() == 8);
            assert_eq!(stop(&mut server, signal), Some(code));
            fixture.assert_clean();
        }
    }
}

#[test]
fn cancelled_calls_stop_ffmpeg_and_free_their_slots() {
    let fixture = Fixture::new("ffmpeg");
    let mut server = fixture
        .command(env!("CARGO_BIN_EXE_aurascribe"))
        .arg("mcp")
        .spawn()
        .unwrap();
    let mut input = server.stdin.take().unwrap();
    let mut replies = BufReader::new(server.stdout.take().unwrap()).lines();
    for round in 1..=2 {
        for id in 1..=8 {
            // Half of the calls also hold a partial MP3 in the output folder.
            writeln!(input, "{}", call(id, id % 2 == 0)).unwrap();
        }
        wait_for("8 programs", || fixture.running() == 8);
        assert_eq!(fixture.count("tmp"), 8);
        writeln!(input, "{}", call(9, false)).unwrap();
        let reply: Value = serde_json::from_str(&replies.next().unwrap().unwrap()).unwrap();
        assert_eq!(reply["error"]["code"], -32000);
        assert_eq!(fixture.count("pids"), 8 * round);
        for id in 1..=8 {
            let cancel = json!({"jsonrpc":"2.0", "method":"notifications/cancelled",
                "params":{"requestId":id}});
            writeln!(input, "{cancel}").unwrap();
        }
        wait_for("0 programs and folders", || {
            fixture.running() == 0 && fixture.count("tmp") == 0
        });
        // Let the server collect the finished calls.
        std::thread::sleep(Duration::from_millis(200));
        fixture.assert_clean();
    }
    drop(input);
    assert!(server.wait().unwrap().success());
}

#[test]
fn an_ignored_hangup_stays_ignored() {
    let fixture = Fixture::new("ffmpeg");
    let mut child = fixture
        .command("sh")
        .args(["-c", "trap '' HUP; exec \"$0\" \"$@\""])
        .args([env!("CARGO_BIN_EXE_aurascribe"), "transcribe", "a.wav"])
        .spawn()
        .unwrap();
    wait_for("FFmpeg", || fixture.running() == 1);
    assert!(kill("HUP", &child.id().to_string()));
    std::thread::sleep(Duration::from_millis(300));
    assert!(child.try_wait().unwrap().is_none());
    assert_eq!(stop(&mut child, "TERM"), Some(143));
    fixture.assert_clean();
}
