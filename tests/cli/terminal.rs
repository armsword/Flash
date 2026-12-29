//! Exercise the same executable and terminal protocol as an interactive user.
use super::{Fixture, response, serve};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde_json::json;
use std::{
    fs,
    io::{Read, Write},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};

struct Terminal {
    child: Box<dyn Child + Send + Sync>,
    _master: Box<dyn MasterPty + Send>,
    input: Box<dyn Write + Send>,
    output: Receiver<Vec<u8>>,
    parser: vt100::Parser,
    raw: Vec<u8>,
}

impl Terminal {
    fn launch(fixture: &Fixture) -> Self {
        let size = PtySize {
            rows: 30,
            cols: 96,
            ..Default::default()
        };
        let pty = native_pty_system().openpty(size).unwrap();
        let mut cmd = CommandBuilder::new(env!("CARGO_BIN_EXE_flash"));
        cmd.cwd(fixture.root.path());
        for (key, _) in std::env::vars_os() {
            let name = key.to_string_lossy();
            if name.starts_with("FLASH_")
                || matches!(name.as_ref(), "OPENAI_API_KEY" | "DEEPSEEK_API_KEY")
            {
                cmd.env_remove(key);
            }
        }
        cmd.env("FLASH_HOME", fixture.home.path());
        cmd.env("TERM", "xterm-256color");
        let child = pty.slave.spawn_command(cmd).unwrap();
        drop(pty.slave);
        let input = pty.master.take_writer().unwrap();
        let mut reader = pty.master.try_clone_reader().unwrap();
        let (send, output) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = [0; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || send.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            _master: pty.master,
            input,
            output,
            parser: vt100::Parser::new(size.rows, size.cols, 0),
            raw: vec![],
        }
    }

    fn connect(fixture: &Fixture, url: &str) -> Self {
        let mut t = Self::launch(fixture);
        t.see("选择模型服务");
        t.send("3");
        t.see("配置 本地模型");
        t.paste(url);
        t.send("\rtest-model\r\r");
        t.see("编程");
        t
    }

    fn send(&mut self, keys: &str) {
        self.input.write_all(keys.as_bytes()).unwrap();
        self.input.flush().unwrap();
    }

    fn paste(&mut self, text: &str) {
        self.send(&format!("\x1b[200~{text}\x1b[201~"));
    }

    // Wait for a rendered frame, never a fixed sleep. None means wait for EOF.
    fn expect(&mut self, label: Option<&str>) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if label.is_some_and(|s| self.parser.screen().contents().contains(s)) {
                return;
            }
            match self
                .output
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(chunk) => {
                    self.parser.process(&chunk);
                    self.raw.extend_from_slice(&chunk);
                }
                Err(RecvTimeoutError::Disconnected) if label.is_none() => return,
                Err(err) => panic!(
                    "waiting for {label:?}: {err}\n{}",
                    self.parser.screen().contents()
                ),
            }
        }
    }

    fn see(&mut self, label: &str) {
        self.expect(Some(label));
        assert!(self.parser.screen().alternate_screen());
        assert!(self.parser.screen().bracketed_paste());
    }

    fn quit(mut self) {
        self.send("\x04");
        self.expect_exit();
    }

    fn expect_exit(&mut self) {
        self.expect(None);
        assert!(self.child.wait().unwrap().success());
        assert!(!self.parser.screen().alternate_screen());
        assert!(!self.parser.screen().bracketed_paste());
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[test]
fn first_launch_masks_paste_and_restores_the_terminal() {
    let f = Fixture::new();
    let mut t = Terminal::launch(&f);
    t.see("选择模型服务");
    t.send("1");
    t.see("API Key");
    t.paste("dummy-secret-key");
    t.see("••••");
    t.send("\x1b");
    t.see("选择模型服务");
    assert!(!String::from_utf8_lossy(&t.raw).contains("dummy-secret-key"));
    t.send("\x1b");
    t.see("/model");
    t.quit();
    assert!(!f.home.path().join("settings/model.json").exists());
}

#[test]
fn bare_flash_remembers_the_model_and_can_review_apply_and_undo() {
    let f = Fixture::new();
    let note = f.root.path().join("note");
    fs::write(&note, "before\n").unwrap();
    let (url, server) = serve(vec![
        response("收到问题", &[]),
        response("", &[("read", "read", json!({"path":"note"}))]),
        response(
            "",
            &[(
                "edit",
                "edit",
                json!({"path":"note","old":"before","new":"after"}),
            )],
        ),
        response("已提出修改", &[]),
    ]);

    let mut t = Terminal::connect(&f, &url);
    t.paste("第一行\n第二行");
    t.send("\r");
    t.see("收到问题");
    t.send("请修改\r");
    t.see("待审阅");
    let requests = server.join().unwrap();
    let messages = &requests[1]["messages"];
    assert_eq!(messages[1]["content"], "第一行\n第二行");
    assert_eq!(messages[2]["content"], "收到问题");
    assert_eq!(requests[1]["model"], "test-model");
    assert_eq!(fs::read_to_string(&note).unwrap(), "before\n");
    t.quit();

    let mut t = Terminal::launch(&f);
    t.see("test-model");
    t.send("\x12");
    t.see("项目历史");
    t.send("\r");
    t.see("已打开本地记录");
    t.send("\x07");
    t.see("代码变更");
    t.see("+after");
    t.send("a");
    t.see("仍然应用");
    assert_eq!(fs::read_to_string(&note).unwrap(), "before\n");
    t.send("y");
    t.see("已应用补丁");
    assert_eq!(fs::read_to_string(&note).unwrap(), "after\n");
    t.send("/undo\r");
    t.see("确认撤销");
    t.send("y");
    t.see("已撤销补丁");
    assert_eq!(fs::read_to_string(&note).unwrap(), "before\n");
    t.quit();
}

#[test]
fn temporary_local_model_does_not_overwrite_the_saved_configuration() {
    let f = Fixture::new();
    let mut t = Terminal::launch(&f);
    t.see("选择模型服务");
    t.send("3\rusual\r\r");
    t.see("编程");
    let path = f.home.path().join("settings/model.json");
    let saved = fs::read(&path).unwrap();
    t.send("/model\r");
    t.see("切换模型服务");
    t.send("3\rscratch\r\x1b[A ");
    t.see("开始对话");
    t.send("\r\r");
    t.see("编程");
    t.see("scratch");
    t.quit();
    assert_eq!(fs::read(&path).unwrap(), saved);
    let mut t = Terminal::launch(&f);
    t.see("usual");
    t.quit();
}

#[test]
fn resume_an_interrupted_apply_or_undo_after_an_offline_restart() {
    use flash::{
        project::Project,
        run::{Direction, Event},
    };
    let f = Fixture::new();
    let (url, server) = serve(vec![
        response(
            "",
            &[
                ("one", "create", json!({"path":"one", "content":"first"})),
                ("two", "create", json!({"path":"two", "content":"second"})),
            ],
        ),
        response("proposed", &[]),
    ]);
    let run = f.json(&["run", "create both", "--base-url", &url, "--model", "local"]);
    let id = run["id"].as_str().unwrap();
    server.join().unwrap();
    let project = Project::open(f.root.path(), f.home.path()).unwrap();
    let one = f.root.path().join("one");
    let two = f.root.path().join("two");
    for (direction, prompt) in [
        (Direction::Apply, "继续写入"),
        (Direction::Undo, "继续撤销"),
    ] {
        project
            .writer(id)
            .unwrap()
            .append(Event::Publishing { direction })
            .unwrap();
        // Simulate termination after only one of the two file operations.
        let applying = direction == Direction::Apply;
        if applying {
            fs::write(&one, "first").unwrap();
        } else {
            fs::remove_file(&one).unwrap();
        }
        let mut t = Terminal::launch(&f);
        t.see("选择模型服务");
        t.send("\x1b");
        t.see("/model");
        t.send(&format!("/history {id}\r"));
        t.see("补丁操作中断");
        t.send("/resume\r");
        t.see(prompt);
        assert_eq!(two.exists(), !applying);
        t.send("n");
        t.see("补丁操作中断");
        assert_eq!(two.exists(), !applying);
        t.send(if applying { "/resume\r" } else { "\x07" });
        t.see(prompt);
        t.send("y");
        t.see(if applying {
            "已应用补丁"
        } else {
            "已撤销补丁"
        });
        t.quit();
        assert_eq!(one.exists(), applying);
        assert_eq!(two.exists(), applying);
        assert_ne!(project.summary(id).unwrap().status, "publishing");
    }
}

#[test]
fn reopening_a_verification_keeps_the_conversation_but_not_check_permission() {
    let f = Fixture::new();
    let (url, server) = serve(vec![
        response(
            "",
            &[("write", "create", json!({"path":"note","content":"hi"}))],
        ),
        response("已提议", &[]),
        response("有两个字符", &[]),
        response("答案还在", &[]),
    ]);
    let mut t = Terminal::connect(&f, &url);
    t.send("新建文件\r");
    t.see("待审阅");
    t.send("\x1b[Z");
    t.see("只读");
    t.send("多少个字符\r");
    t.see("有两个字符");
    t.send("\x1b[Z/check test -f note\r");
    t.see("允许执行");
    t.send("y");
    t.see("检查通过");
    t.quit();

    let mut t = Terminal::launch(&f);
    t.see("编程");
    t.send("/history\r");
    t.see("项目历史");
    t.send("\r");
    t.see("复验补丁");
    t.see("有两个字符");
    t.send("还记得吗\r");
    t.see("答案还在");
    t.quit();
    let requests = server.join().unwrap();
    let last = requests.last().unwrap();
    assert_eq!(last["messages"][1]["content"], "新建文件");
    assert_eq!(last["messages"][2]["content"], "已提议");
    assert_eq!(last["messages"][3]["content"], "多少个字符");
    assert_eq!(last["messages"][4]["content"], "有两个字符");
    assert!(
        !last["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["function"]["name"] == "check")
    );
    assert!(!f.root.path().join("note").exists());
}

#[test]
fn cancelling_initial_setup_exits_without_entering_an_unconfigured_chat() {
    let f = Fixture::new();
    let mut t = Terminal::launch(&f);
    t.see("选择模型服务");
    t.send("1");
    t.see("API Key");
    t.send("\x03");
    t.expect_exit();
    assert!(!f.home.path().join("settings/model.json").exists());
    let mut t = Terminal::launch(&f);
    t.see("选择模型服务");
    t.quit();
}

#[test]
fn failed_verification_offers_review_without_an_apply_shortcut() {
    let f = Fixture::new();
    let (url, server) = serve(vec![
        response(
            "",
            &[("write", "create", json!({"path":"note","content":"hi"}))],
        ),
        response("已提议", &[]),
    ]);
    let mut t = Terminal::connect(&f, &url);
    t.send("新建文件\r");
    t.see("待审阅");
    t.send("/check false\r");
    t.see("允许执行");
    t.send("y");
    t.see("检查失败");
    t.see("Ctrl+O 执行记录");
    assert!(!t.parser.screen().contents().contains("/apply"));
    t.send("\x07");
    t.see("此任务尚不能应用");
    t.send("ay");
    t.send("\x1b");
    t.see("检查失败");
    t.quit();
    assert!(!f.root.path().join("note").exists());
    assert_eq!(server.join().unwrap().len(), 2);
}

#[test]
fn repair_prompt_survives_read_only_mode_and_check_cancellation() {
    let f = Fixture::new();
    let mut t = Terminal::connect(&f, "http://127.0.0.1:1/v1");
    t.send("\x1b[Z");
    t.see("只读");
    t.paste("/fix 保留这条修复说明");
    t.send("\r");
    t.see("请按 Shift+Tab");
    t.see("/fix 保留这条修复说明");
    t.send("\x1b[Z\r");
    t.see("设置检查命令");
    t.send("\x1b");
    t.see("/fix 保留这条修复说明");
    t.send("\x03");
    t.see("输入消息");
    t.quit();
    assert!(f.json(&["runs"]).as_array().unwrap().is_empty());
}
