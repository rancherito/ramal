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
    /// Falta `--yes`: responde qué pasaría y no hace nada.
    fn asks(&self, args: &[&str]) {
        let o = self.raw(args);
        assert_eq!(o.status.code(), Some(3), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
        let v: Value = serde_json::from_slice(&o.stderr).unwrap();
        assert!(!v["effect"].as_str().unwrap().is_empty());
        self.ok(&[args, &["--yes"]].concat());
    }
    fn write(&self, rel: &str, text: &str) {
        std::fs::write(self.root().join(rel), text).unwrap();
    }
    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.root().join(rel)).unwrap()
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
fn commits_can_be_shaped_and_undone() {
    let t = T(tempfile::tempdir().unwrap());
    t.repo("r");
    t.write("r/a", "1\n2\n3\n");
    t.ok(&["commit", "-r", "r", "-m", "uno", "--all"]);
    t.write("r/a", "uno\n2\ntres\n");
    // Solo una de las dos líneas, a partir del parche que da `diff`.
    t.write("p", "--- a/a\n+++ b/a\n@@ -1,3 +1,3 @@\n-1\n+uno\n 2\n 3\n");
    let st = t.ok(&["commit", "-r", "r", "-m", "parte", "--patch", "p"]);
    assert_eq!(st["files"][0]["path"], "a", "la otra línea sigue pendiente");
    let head = |f: &str| t.ok(&["log", "-r", "r"])[0][f].as_str().unwrap().to_owned();
    let d = t.ok(&["show", "-r", "r", &head("sha")]);
    assert_eq!((&d["message"], &d["files"][0]["added"]), (&"parte".into(), &1.into()));
    assert!(String::from_utf8(t.raw(&["show", "-r", "r", "HEAD", "a"]).stdout).unwrap().contains("+uno\n"));

    t.ok(&["commit", "-r", "r", "--amend", "--all"]);
    assert_eq!((head("subject").as_str(), t.ok(&["log", "-r", "r"]).as_array().unwrap().len()), ("parte", 2));
    t.ok(&["commit", "-r", "r", "--amend", "-m", "otro nombre"]);
    assert_eq!(head("subject"), "otro nombre");
    let b = t.ok(&["blame", "-r", "r", "a", "--lines", "2-3"]);
    assert_eq!((&b[0]["text"], &b[1]["line"], &b[1]["author"]), (&"2".into(), &3.into(), &"P".into()));
    t.err(&["blame", "-r", "r", "a", "--lines", "3-1"], 2);

    t.ok(&["tag", "-r", "r", "v1"]);
    t.ok(&["revert", "-r", "r", "v1"]);
    assert_eq!(t.read("r/a"), "1\n2\n3\n");
    t.ok(&["undo", "-r", "r"]);
    assert_eq!(head("subject"), "otro nombre");
    assert_eq!(t.ok(&["log", "-r", "r", "a", "-n", "1"]).as_array().unwrap().len(), 1);
    t.write("r/x.log", "x\n");
    assert!(t.ok(&["ignore", "-r", "r", "*.log"])["files"].as_array().unwrap().iter().all(|f| f["path"] != "x.log"));
    t.err(&["show", "-r", "r", "--", "--all"], 1);
}

#[test]
fn branches_conflicts_and_drafts() {
    let t = T(tempfile::tempdir().unwrap());
    t.repo("r");
    let r = "r";
    t.write("r/a", "base\n");
    t.ok(&["commit", "-r", r, "-m", "base", "--all"]);
    t.ok(&["switch", "-r", r, "tema", "--create"]);
    t.write("r/a", "tema\n");
    t.ok(&["commit", "-r", r, "-m", "tema", "--all"]);
    t.ok(&["switch", "-r", r, "main"]);
    t.write("r/a", "main\n");
    t.ok(&["commit", "-r", r, "-m", "main", "--all"]);

    let o = t.raw(&["merge", "-r", r, "tema"]);
    assert_eq!(o.status.code(), Some(1));
    let v: Value = serde_json::from_slice(&o.stderr).unwrap();
    assert_eq!((&v["status"]["in_progress"], &v["status"]["files"][0]["state"]), (&"merge".into(), &"conflicted".into()));
    t.err(&["commit", "-r", r, "-m", "x", "--all"], 1);
    t.asks(&["abort", "-r", r]);
    t.err(&["merge", "-r", r, "tema"], 1);
    t.err(&["resolve", "-r", r, "a"], 2);
    t.ok(&["resolve", "-r", r, "a", "--theirs"]);
    assert_eq!(t.ok(&["continue", "-r", r, "-m", "mezcla"])["in_progress"], Value::Null);
    assert_eq!(t.read("r/a"), "tema\n");

    t.ok(&["rename", "-r", r, "tema", "listo"]);
    t.err(&["delete-branch", "-r", r, "main", "--yes"], 1);
    t.err(&["delete-branch", "-r", r, "tema", "--yes"], 1);
    t.asks(&["delete-branch", "-r", r, "listo"]);
    assert_eq!(t.ok(&["branches", "-r", r]).as_array().unwrap().len(), 1);

    t.write("r/a", "uno\n");
    t.write("r/b", "dos\n");
    t.ok(&["stash", "-r", r, "-m", "A", "a"]);
    assert_eq!(t.ok(&["stash", "-r", r, "-m", "B"])["files"], serde_json::json!([]));
    let list = t.ok(&["stashes", "-r", r]);
    let (b, a) = (list[0]["sha"].as_str().unwrap(), list[1]["sha"].as_str().unwrap());
    assert_eq!(t.ok(&["unstash", "-r", r, &a[..10]])["files"][0]["path"], "a");
    t.asks(&["drop", "-r", r, b]);
    t.err(&["drop", "-r", r, b, "--yes"], 1);
}

#[test]
fn remotes_from_start_to_end() {
    let t = T(tempfile::tempdir().unwrap());
    git(&t.root(), &["init", "-q", "--bare", "-b", "main", "r.git"]);
    let url = t.root().join("r.git");
    let url = url.to_str().unwrap();
    assert_eq!(t.ok(&["init", "a"])["repo"], "a");
    let conf = |d: &str| {
        for (k, v) in [("user.name", "P"), ("user.email", "p@example.com"), ("commit.gpgsign", "false")] {
            git(&t.root().join(d), &["config", k, v]);
        }
    };
    conf("a");
    t.ok(&["remote", "-r", "a", url]);
    assert_eq!(t.ok(&["remote", "-r", "a"])[0]["url"], *url);
    t.write("a/f", "1\n");
    t.ok(&["commit", "-r", "a", "-m", "uno", "--all"]);
    t.ok(&["push", "-r", "a"]);
    assert!(t.err(&["undo", "-r", "a"], 1).contains("remoto"));
    t.ok(&["clone", url, "b", "--alias", "copia"]);
    conf("b");
    t.err(&["clone", url, "b"], 1);
    t.write("a/f", "2\n");
    t.ok(&["commit", "-r", "a", "-m", "dos", "--all"]);
    t.ok(&["push", "-r", "a"]);

    // Con cambios propios no se toca; limpio, se adelanta.
    t.write("b/f", "mio\n");
    let v = t.ok(&["pull", "--all"]);
    assert_eq!((&v["updated"], &v["skipped"][0]["repo"]), (&serde_json::json!([]), &"copia".into()));
    assert_eq!(t.read("b/f"), "mio\n");
    git(&t.root().join("b"), &["checkout", "-q", "f"]);
    assert_eq!(t.ok(&["pull", "--all"])["updated"][0]["commits"], 1);
    assert_eq!(t.read("b/f"), "2\n");

    // Reescribir el remoto exige confirmarlo.
    t.ok(&["commit", "-r", "a", "--amend", "-m", "dos, corregido"]);
    t.err(&["push", "-r", "a"], 1);
    t.asks(&["push", "-r", "a", "--force"]);
    assert_eq!(t.ok(&["fetch", "-r", "copia"])["behind"], 1);
    assert_eq!(t.ok(&["incoming", "-r", "copia"])["commits"][0]["subject"], "dos, corregido");
    assert_eq!(t.ok(&["pin", "copia"])["pinned"], true);
    assert_eq!(t.ok(&["pin", "copia", "--off"])["pinned"], false);
}

#[test]
fn settings() {
    let t = T(tempfile::tempdir().unwrap());
    t.repo("r");
    t.ok(&["add", "r", "--alias", "mio"]);
    assert_eq!(t.ok(&["config"])["background"], true);
    assert_eq!(t.ok(&["config", "background", "false"])["background"], false);
    assert_eq!(t.ok(&["config", "theme", "Dark"])["theme"], "Dark");
    t.err(&["config", "theme", "Sepia"], 2);
    t.err(&["config", "repos", "[]"], 2);
    t.asks(&["config", "check_secrets", "false"]);
    assert_eq!(t.ok(&["config", "editor", "Zed"])["editor"], "Zed");
    assert_eq!(t.ok(&["repos"])[0]["repo"], "mio", "los ajustes no tocan la lista");
}

#[test]
fn patches_are_checked_for_credentials() {
    let t = T(tempfile::tempdir().unwrap());
    t.repo("r");
    let pw = format!("Clav3{}", "Segura");
    t.write("p", &format!("diff --git a/c b/c\nnew file mode 100644\n--- /dev/null\n+++ b/c\n@@ -0,0 +1,2 @@\n+x\n+password: '{pw}'\n"));
    let o = t.raw(&["commit", "-r", "r", "-m", "x", "--patch", "p"]);
    let v: Value = serde_json::from_slice(&o.stderr).unwrap();
    assert_eq!((&v["secrets"][0]["path"], &v["secrets"][0]["line"]), (&"c".into(), &2.into()));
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
    t.err(&["pull", "--force"], 2);
    t.err(&["status", "-r"], 2);
    t.err(&["pull", "sobra"], 2);
    assert!(t.raw(&["help"]).status.success());
}
