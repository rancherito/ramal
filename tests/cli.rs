//! Pruebas del binario, como lo usaría un agente.
use serde_json::Value;
use std::path::Path;
use std::process::{Command, Output};

struct T(tempfile::TempDir);

impl T {
    fn root(&self) -> std::path::PathBuf {
        self.0.path().canonicalize().unwrap()
    }
    fn raw(&self, args: &[&str]) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_ramal"));
        c.args(args).env("RAMAL_CONFIG_DIR", self.root().join("cfg")).current_dir(self.root()).output().unwrap()
    }
    fn ok(&self, args: &[&str]) -> Value {
        let o = self.raw(args);
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice(&o.stdout).unwrap()
    }
    fn err(&self, args: &[&str], code: i32) -> String {
        let o = self.raw(args);
        assert_eq!(o.status.code(), Some(code), "{args:?}");
        assert!(o.stdout.is_empty());
        let v: Value = serde_json::from_slice(&o.stderr).unwrap();
        v["error"].as_str().unwrap().to_owned()
    }
    fn repo(&self, rel: &str) {
        let p = self.root().join(rel);
        std::fs::create_dir_all(&p).unwrap();
        git(&p, &["init", "-q", "-b", "main"]);
        for (k, v) in [("user.name", "P"), ("user.email", "p@example.com"), ("commit.gpgsign", "false")] {
            git(&p, &["config", k, v]);
        }
    }
}

fn git(p: &Path, a: &[&str]) {
    assert!(Command::new("git").args(a).current_dir(p).status().unwrap().success());
}

#[test]
fn an_agent_can_work_by_alias() {
    let t = T(tempfile::tempdir().unwrap());
    t.repo("uno/docs");
    t.repo("dos/docs");
    let d = t.root().join("uno/docs");
    t.ok(&["add", "uno/docs", "--alias", "web - docs"]);
    t.ok(&["add", "dos/docs"]);
    assert!(t.err(&["status", "-r", "docs"], 1).contains("varios"));
    assert!(t.err(&["status", "-r", "nada"], 1).contains("No conozco"));

    std::fs::write(d.join("a.txt"), "a\n").unwrap();
    std::fs::write(d.join("b.txt"), "b\n").unwrap();
    let r = ["-r", "WEB - docs"];
    assert_eq!(t.ok(&["status", r[0], r[1]])["files"].as_array().unwrap().len(), 2);
    let list = t.ok(&["repos", "--pending"]);
    assert_eq!((list.as_array().unwrap().len(), &list[0]["repo"]), (1, &Value::from("web - docs")));
    let p = t.raw(&["diff", r[0], r[1], "a.txt"]);
    assert!(String::from_utf8_lossy(&p.stdout).ends_with("@@ -0,0 +1 @@\n+a\n"));

    t.err(&["commit", r[0], r[1], "-m", "x"], 2);
    t.err(&["commit", r[0], r[1], "-m", "x", "otro.txt"], 1);
    let st = t.ok(&["commit", r[0], r[1], "-m", "primero", "a.txt"]);
    assert_eq!(st["files"][0]["path"], "b.txt", "solo entra lo indicado");
    assert_eq!(t.ok(&["log", r[0], r[1]])[0]["subject"], "primero");
    assert_eq!(t.ok(&["stash", r[0], r[1]])["files"], serde_json::json!([]));
    assert_eq!(t.ok(&["unstash", r[0], r[1]])["files"][0]["path"], "b.txt");
    assert_eq!(t.ok(&["switch", r[0], r[1], "tema", "--create"])["branch"], "tema");

    git(&t.root(), &["init", "-q", "--bare", "remoto.git"]);
    assert!(t.err(&["push", r[0], r[1]], 1).contains("remoto"));
    git(&d, &["remote", "add", "origin", "../../remoto.git"]);
    assert_eq!(t.ok(&["push", r[0], r[1]])["published"], true);
    assert_eq!(t.ok(&["fetch", "--all"])["failed"], serde_json::json!([]));

    t.ok(&["alias", "web - docs", "documentos"]);
    assert_eq!(t.ok(&["status", "-r", "documentos"])["branch"], "tema");
    t.ok(&["forget", "documentos"]);
    assert_eq!(t.ok(&["repos"]).as_array().unwrap().len(), 1);
    assert!(d.exists());
}

#[test]
fn commits_with_credentials_need_a_person() {
    let t = T(tempfile::tempdir().unwrap());
    t.repo("r");
    let pw = format!("Clav3{}", "Segura");
    std::fs::write(t.root().join("r/a.mjs"), format!("const c = {{ password: '{pw}' }};\n")).unwrap();
    let o = t.raw(&["commit", "-r", "r", "-m", "x", "--all"]);
    assert_eq!(o.status.code(), Some(1));
    let text = String::from_utf8(o.stderr).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((&v["secrets"][0]["path"], &v["secrets"][0]["line"]), (&Value::from("a.mjs"), &Value::from(1)));
    assert!(!text.contains(&pw), "nunca repite el valor");
    assert_eq!(t.ok(&["commit", "-r", "r", "-m", "x", "--all", "--allow-secrets"])["files"], serde_json::json!([]));
}

#[test]
fn a_bad_setting_keeps_the_list() {
    let t = T(tempfile::tempdir().unwrap());
    t.repo("uno");
    t.repo("dos");
    t.ok(&["add", "uno", "--alias", "mi uno"]);
    let file = t.root().join("cfg/config.json");
    let text = std::fs::read_to_string(&file).unwrap().replace("\"System\"", "\"Sepia\"");
    std::fs::write(&file, text).unwrap();
    t.ok(&["add", "dos"]);
    let names: Vec<_> = t.ok(&["repos"]).as_array().unwrap().iter().map(|r| r["repo"].clone()).collect();
    assert_eq!(names, ["dos", "mi uno"]);
}

#[test]
fn mistakes_are_reported() {
    let t = T(tempfile::tempdir().unwrap());
    t.err(&["psuh"], 2);
    t.err(&["push", "--force"], 2);
    t.err(&["status", "-r"], 2);
    t.err(&["pull", "sobra"], 2);
    assert!(t.raw(&["help"]).status.success());
}
