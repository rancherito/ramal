//! Pruebas del motor contra repositorios reales y temporales.

use ramal::git::diff::{self, Diff, LineKind, Options};
use ramal::git::ops::{self, CommitRequest, Push, Side};
use ramal::git::patch::{self, Direction};
use ramal::git::status::{self, FileChange, FileKind, Pending, RepoInfo, Status};
use ramal::git::{cmd, cmd::Cancel, history, refs, refs::Refs};
use ramal::secrets::{self, Target};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

struct T {
    dir: TempDir,
    repo: RepoInfo,
}

fn setup() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let trash = std::env::temp_dir().join(format!("ramal-test-trash-{}", std::process::id()));
        std::fs::create_dir_all(&trash).unwrap();
        ops::TRASH_DIR.set(trash).unwrap();
        cmd::load_user_path();
    });
}

fn configure(p: &Path) {
    for (k, v) in [("user.name", "Prueba"), ("user.email", "p@example.com"), ("commit.gpgsign", "false"), ("core.autocrlf", "false")] {
        cmd::write(p, &["config", k, v]).unwrap();
    }
}

impl T {
    fn new() -> Self {
        setup();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("repo");
        ops::init(&root).unwrap();
        configure(&root);
        Self { repo: RepoInfo::open(&root).unwrap(), dir }
    }
    fn with(files: &[(&str, &str)]) -> Self {
        let t = Self::new();
        for (p, c) in files {
            t.put(p, c);
        }
        t.commit_all("inicial");
        t
    }
    fn root(&self) -> &Path {
        &self.repo.root
    }
    fn put(&self, p: &str, c: &str) {
        let f = self.root().join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, c).unwrap();
    }
    fn get(&self, p: &str) -> String {
        std::fs::read_to_string(self.root().join(p)).unwrap()
    }
    fn git(&self, a: &[&str]) -> String {
        cmd::write(self.root(), a).unwrap()
    }
    fn status(&self) -> Status {
        status::load(&self.repo).unwrap()
    }
    fn file(&self, p: &str) -> FileChange {
        self.status().files.into_iter().find(|f| f.path == p).unwrap_or_else(|| panic!("falta {p}"))
    }
    fn commit(&self, files: Vec<FileChange>, patches: Vec<Vec<u8>>, msg: &str) {
        ops::commit(&self.repo, &CommitRequest { files, patches, message: msg.into(), amend: false }).unwrap();
    }
    fn commit_all(&self, msg: &str) {
        self.commit(self.status().files, vec![], msg);
    }
    fn diff(&self, p: &str) -> Diff {
        let st = self.status();
        diff::worktree(self.root(), &self.file(p), st.head.is_none(), Options::default()).unwrap()
    }
    fn head(&self, p: &str) -> String {
        String::from_utf8(cmd::read(self.root(), &["show", &format!("HEAD:{p}")]).unwrap()).unwrap()
    }
}

/// Selecciona las líneas cuyo contenido (con su signo) está en `want`.
fn pick(d: &Diff, want: &[&str]) -> Vec<bool> {
    (0..d.lines.len())
        .map(|i| {
            let sign = match d.lines[i].kind {
                LineKind::Add => '+',
                LineKind::Del => '-',
                _ => return false,
            };
            want.contains(&format!("{sign}{}", d.text(i)).as_str())
        })
        .collect()
}

#[test]
fn status_covers_every_kind_and_odd_names() {
    let t = T::with(&[("mod.txt", "a\n"), ("del.txt", "b\n"), ("viejo.txt", "uno\ndos\ntres\n"), ("recreado.txt", "x\n")]);
    t.put("mod.txt", "A\n");
    std::fs::remove_file(t.root().join("del.txt")).unwrap();
    t.git(&["mv", "viejo.txt", "nuevo nombre.txt"]);
    t.git(&["rm", "-q", "--cached", "recreado.txt"]);
    t.put("carpeta/ñandú [1]*.txt", "z\n");
    let st = t.status();
    let got: Vec<_> = st.files.iter().map(|f| (f.path.as_str(), f.kind)).collect();
    assert_eq!(
        got,
        [
            ("carpeta/ñandú [1]*.txt", FileKind::New),
            ("del.txt", FileKind::Deleted),
            ("mod.txt", FileKind::Modified),
            ("nuevo nombre.txt", FileKind::Renamed),
            ("recreado.txt", FileKind::Modified),
        ]
    );
    assert_eq!(st.branch.as_deref(), Some("main"));
    t.commit_all("todo");
    assert!(t.status().files.is_empty());
    assert_eq!(t.head("carpeta/ñandú [1]*.txt"), "z\n");
}

#[test]
fn first_commit_and_undo() {
    let t = T::new();
    t.put("a.txt", "1\n");
    t.put("b.txt", "2\n");
    t.git(&["add", "b.txt"]);
    let st = t.status();
    assert!(st.head.is_none());
    assert_eq!(t.diff("b.txt").added, 1);
    t.commit(vec![t.file("a.txt")], vec![], "solo a");
    assert_eq!(t.status().files.len(), 1, "b.txt no estaba elegido");
    assert_eq!(ops::undo_commit(t.root()).unwrap(), "solo a");
    assert!(t.status().head.is_none());
    assert_eq!(t.status().files.len(), 2);
}

#[test]
fn commit_takes_only_selected_files_even_if_others_are_staged() {
    let t = T::with(&[("a", "1\n"), ("b", "1\n")]);
    t.put("a", "2\n");
    t.put("b", "2\n");
    t.git(&["add", "."]);
    t.commit(vec![t.file("a")], vec![], "# a con almohadilla");
    assert_eq!((t.head("a").as_str(), t.head("b").as_str()), ("2\n", "1\n"));
    assert_eq!(t.get("b"), "2\n", "el archivo en disco no se toca");
    assert_eq!(ops::last_message(t.root()).unwrap(), "# a con almohadilla");
}

#[test]
fn amend_adds_changes_and_message() {
    let t = T::with(&[("a", "1\n")]);
    t.put("a", "2\n");
    let req = CommitRequest { files: t.status().files, patches: vec![], message: "corregido\n\ncuerpo".into(), amend: true };
    ops::commit(&t.repo, &req).unwrap();
    assert_eq!(t.head("a"), "2\n");
    assert_eq!(history::page(t.root(), "HEAD", 0, Default::default()).unwrap().commits.len(), 1);
    assert_eq!(ops::last_message(t.root()).unwrap(), "corregido\n\ncuerpo");
}

/// Miles de archivos nuevos, como los que deja una compilación sin ignorar.
fn crowded() -> (T, CommitRequest) {
    let t = T::with(&[("a", "1\n")]);
    for i in 0..3000 {
        t.put(&format!("salida/{}/archivo {i}", i % 50), &i.to_string());
    }
    let files = t.status().files;
    assert_eq!(files.len(), 3000);
    (t, CommitRequest { files, patches: vec![], message: "muchos".into(), amend: false })
}

#[test]
fn a_big_commit_tells_how_far_along_it_is() {
    let (t, req) = crowded();
    let mut seen = Vec::new();
    ops::commit_with(&t.repo, &req, &Cancel::default(), |p| seen.push(p.fraction)).unwrap();
    assert_eq!(seen.pop(), Some(None), "al empezar el commit ya no hay porcentaje");
    let seen: Vec<f32> = seen.into_iter().flatten().collect();
    assert!(seen.len() > 5 && seen.is_sorted() && seen.iter().all(|f| *f < 1.0), "{seen:?}");
    assert!(t.status().files.is_empty());
}

#[cfg(unix)]
#[test]
fn a_big_commit_can_be_cancelled() {
    let (t, req) = crowded();
    let cancel = Cancel::default();
    // Con una parte ya preparada.
    let e = ops::commit_with(&t.repo, &req, &cancel, |p| if p.fraction > Some(0.3) { cancel.cancel() }).unwrap_err();
    assert!(e.cancelled);
    assert_eq!(ops::last_message(t.root()).unwrap(), "inicial");
    assert_eq!(t.status().files, req.files, "todo sigue como estaba");
    assert!(!t.repo.git_dir.join("index.lock").exists());
    ops::commit(&t.repo, &req).unwrap();
    assert!(t.status().files.is_empty());
}

#[test]
fn a_big_folder_that_became_a_file() {
    let t = T::new();
    for i in 0..1200 {
        t.put(&format!("carpeta/{i}"), &i.to_string());
    }
    t.commit_all("inicial");
    std::fs::remove_dir_all(t.root().join("carpeta")).unwrap();
    t.put("carpeta", "ahora soy un archivo\n");
    t.commit_all("cambio");
    assert_eq!(t.head("carpeta"), "ahora soy un archivo\n");
    assert!(t.status().files.is_empty());
}

#[test]
fn past_the_point_of_no_return_cancelling_does_nothing() {
    let c = Cancel::default();
    c.seal().unwrap();
    c.cancel();
    assert!(!c.open() && c.seal().is_ok());
    let c = Cancel::default();
    c.cancel();
    assert!(c.seal().unwrap_err().cancelled);
}

#[test]
fn partial_commit_of_lines_in_several_hunks() {
    let base: String = (1..=40).map(|i| format!("l{i}\n")).collect();
    let t = T::with(&[("f", &base)]);
    let edited = base.replace("l2\n", "l2\nnuevoA\nnuevoB\n").replace("l20\n", "L20\n").replace("l39\n", "");
    t.put("f", &edited);
    let d = t.diff("f");
    let p = patch::build(&d, &pick(&d, &["+nuevoB", "+L20", "-l20", "-l39"]), Direction::Stage).unwrap();
    t.commit(vec![], vec![p], "parte");
    assert_eq!(t.head("f"), base.replace("l2\n", "l2\nnuevoB\n").replace("l20\n", "L20\n").replace("l39\n", ""));
    assert_eq!(t.get("f"), edited);
}

#[test]
fn partial_commit_of_new_and_deleted_files() {
    let t = T::with(&[("borrado con espacio", "1\n2\n3\n")]);
    std::fs::remove_file(t.root().join("borrado con espacio")).unwrap();
    t.put("nuevo ñ", "a\nb\nc\n");
    let (dn, dd) = (t.diff("nuevo ñ"), t.diff("borrado con espacio"));
    let pn = patch::build(&dn, &pick(&dn, &["+b"]), Direction::Stage).unwrap();
    let pd = patch::build(&dd, &pick(&dd, &["-2"]), Direction::Stage).unwrap();
    t.commit(vec![], vec![pn, pd], "partes");
    assert_eq!(t.head("nuevo ñ"), "b\n");
    assert_eq!(t.head("borrado con espacio"), "1\n3\n");
}

#[test]
fn partial_without_final_newline() {
    let t = T::with(&[("f", "uno\ndos")]);
    t.put("f", "uno\ndos\ntres\ncuatro");
    let d = t.diff("f");
    let p = patch::build(&d, &pick(&d, &["+tres"]), Direction::Stage).unwrap();
    t.commit(vec![], vec![p], "x");
    assert_eq!(t.head("f"), "uno\ndos\ntres\n");
}

/// Toda combinación de líneas debe producir un parche que git acepte, con el
/// resultado exacto, tanto al incluir como al descartar.
#[test]
fn every_selection_applies_exactly() {
    let cases = [
        ("a\nb\nc\nd\n", "a\nB\nC2\nd\ne\n"),
        ("a\nb\nc", "a\nx\nc\n"),
        ("a\nb\n", "b\na"),
        ("", "n1\nn2\n"),
        ("s1\ns2\n", ""),
        ("1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n", "0\n1\n2\n3\n4\n5\n6\n7\n8\n10\n11\n"),
    ];
    let mut checked = 0;
    for (old, new) in cases {
        let t = T::with(&[("f", old)]);
        t.put("f", new);
        let d = t.diff("f");
        let changes: Vec<usize> = (0..d.lines.len()).filter(|&i| d.is_change(i)).collect();
        // Aplica a mano la selección sobre el archivo entero: el diff completo
        // trae los mismos cambios, en el mismo orden, y además todo el contexto.
        let whole = Options { whole_file: true, ..Default::default() };
        let full = diff::worktree(t.root(), &t.file("f"), false, whole).unwrap();
        let expect = |mask: u32, stage: bool| -> Vec<String> {
            let mut n = 0;
            let mut out = Vec::new();
            for i in 0..full.lines.len() {
                let on = mask >> n & 1 == 1;
                n += u32::from(full.is_change(i));
                let keep = match full.lines[i].kind {
                    LineKind::Hunk => false,
                    LineKind::Context => true,
                    LineKind::Add => on == stage,
                    LineKind::Del => on != stage,
                };
                if keep {
                    out.push(full.text(i).to_owned());
                }
            }
            out
        };
        for mask in 1u32..1 << changes.len() {
            let mut sel = vec![false; d.lines.len()];
            for (b, &i) in changes.iter().enumerate() {
                sel[i] = mask >> b & 1 == 1;
            }
            let lines = |s: &str| s.lines().map(str::to_owned).collect::<Vec<_>>();
            t.git(&["reset", "-q", "--", "."]);
            let p = patch::build(&d, &sel, Direction::Stage).unwrap();
            cmd::write_input(t.root(), &["apply", "--cached", "--whitespace=nowarn", "-"], &p)
                .unwrap_or_else(|e| panic!("{old:?}->{new:?} {mask:b}\n{}\n{}", e.detail, String::from_utf8_lossy(&p)));
            let staged = cmd::read_text(t.root(), &["show", ":f"]).unwrap_or_default();
            assert_eq!(lines(&staged), expect(mask, true), "incluir {old:?}->{new:?} {mask:b}");
            // Descartar se comprueba en disco.
            t.git(&["reset", "-q", "--", "."]);
            t.put("f", new);
            let p = patch::build(&d, &sel, Direction::Discard).unwrap();
            cmd::write_input(t.root(), &["apply", "-R", "--whitespace=nowarn", "-"], &p)
                .unwrap_or_else(|e| panic!("-R {old:?}->{new:?} {mask:b}\n{}\n{}", e.detail, String::from_utf8_lossy(&p)));
            let disk = std::fs::read_to_string(t.root().join("f")).unwrap_or_default();
            assert_eq!(lines(&disk), expect(mask, false), "descartar {old:?}->{new:?} {mask:b}");
            checked += 1;
        }
    }
    assert!(checked >= 60, "{checked}");
}

#[test]
fn selection_survives_edits_and_never_includes_unseen_lines() {
    let t = T::with(&[("f", "a\nb\nc\n")]);
    t.put("f", "a\nX\nb\nY\nc\n");
    let old = t.diff("f");
    let sel = pick(&old, &["+X"]);
    t.put("f", "nueva\na\nX\nb\nY\nc\n");
    let new = t.diff("f");
    assert_eq!(patch::remap(&old, &sel, &new), pick(&new, &["+X"]));
}

#[test]
fn discard_restores_files_and_lines() {
    let t = T::with(&[("m", "1\n2\n3\n"), ("d", "x\n"), ("r", "igual\nigual2\n")]);
    t.put("m", "uno\n2\ntres\n");
    let d = t.diff("m");
    ops::discard_lines(&t.repo, "m", &d, &pick(&d, &["-1", "+uno"])).unwrap();
    assert_eq!(t.get("m"), "1\n2\ntres\n");
    std::fs::remove_file(t.root().join("d")).unwrap();
    t.git(&["mv", "r", "r2"]);
    t.put("nuevo", "n\n");
    ops::discard(&t.repo, &t.status().files).unwrap();
    assert!(t.status().files.is_empty(), "{:?}", t.status().files);
    assert_eq!((t.get("m").as_str(), t.get("d").as_str(), t.get("r").as_str()), ("1\n2\n3\n", "x\n", "igual\nigual2\n"));
    assert!(ops::TRASH_DIR.get().unwrap().join("nuevo").exists(), "lo descartado queda recuperable");
}

#[test]
fn branches_merge_conflict_resolve_and_abort() {
    let t = T::with(&[("f", "base\n"), ("g", "g\n")]);
    ops::create_branch(t.root(), "otra", None).unwrap();
    t.put("f", "otra\n");
    t.commit_all("en otra");
    ops::switch(t.root(), "main", false).unwrap();
    t.put("f", "main\n");
    t.commit_all("en main");
    let e = ops::merge(t.root(), "otra").unwrap_err();
    assert!(e.friendly().unwrap().contains("conflictos"), "{}", e.detail);
    let st = t.status();
    assert_eq!((st.pending, st.conflicts()), (Some(Pending::Merge), 1));
    assert!(ops::continue_pending(&t.repo, Pending::Merge, &st.files, "").is_err(), "aún hay marcas");
    ops::abort_pending(t.root(), Pending::Merge).unwrap();
    assert_eq!(t.status().pending, None);
    ops::merge(t.root(), "otra").unwrap_err();
    ops::resolve(t.root(), "f", Side::Theirs).unwrap();
    ops::continue_pending(&t.repo, Pending::Merge, &t.status().files, "").unwrap();
    assert_eq!(t.head("f"), "otra\n");
    let p = history::page(t.root(), "HEAD", 0, Default::default()).unwrap();
    assert_eq!(p.commits[0].parents.len(), 2);
    assert!(p.commits.iter().map(|c| c.graph.lane).max() == Some(1));
    ops::rename_branch(t.root(), "otra", "tercera").unwrap();
    ops::delete_branch(t.root(), "tercera").unwrap();
    assert_eq!(Refs::load(t.root()).unwrap().branches.len(), 1);
    // La regla propia debe coincidir con la de git.
    for n in [
        "ok/ñ", "a", "a.b", "a-", "v1.0", "a@b", "feat/x_y", "con espacio", "", "-a", "a/", "/a", "a//b", ".a", "a/.b", "a.", "a..b",
        "a.lock", "a.lock/b", "a~1", "a^", "a:b", "a?", "a*", "a[b", "a\\b", "a@{b", "HEAD", "a\tb", "a]", "á{b}", "HEAD/x",
    ] {
        let git = !n.is_empty() && cmd::read(t.root(), &["check-ref-format", "--branch", n]).is_ok();
        assert_eq!(ops::valid_branch_name(n), git, "{n:?}");
    }
    // Aquí git la acepta como abreviatura de HEAD, pero no se puede crear.
    assert!(!ops::valid_branch_name("@"));
}

#[test]
fn conflict_where_one_side_deleted_the_file() {
    let t = T::with(&[("f", "base\n")]);
    ops::create_branch(t.root(), "otra", None).unwrap();
    std::fs::remove_file(t.root().join("f")).unwrap();
    t.commit_all("borra");
    ops::switch(t.root(), "main", false).unwrap();
    t.put("f", "editado\n");
    t.commit_all("edita");
    ops::merge(t.root(), "otra").unwrap_err();
    ops::resolve(t.root(), "f", Side::Theirs).unwrap();
    ops::continue_pending(&t.repo, Pending::Merge, &t.status().files, "listo").unwrap();
    assert!(!t.root().join("f").exists());
}

#[test]
fn switch_with_conflicting_changes_offers_stash() {
    let t = T::with(&[("f", "1\n")]);
    ops::create_branch(t.root(), "b", None).unwrap();
    t.put("f", "2\n");
    t.commit_all("b");
    t.put("f", "sucio\n");
    let e = ops::switch(t.root(), "main", false).unwrap_err();
    assert!(e.detail.contains("would be overwritten by"));
    ops::switch_stashing(t.root(), "b", "main", false).unwrap();
    assert_eq!(t.get("f"), "1\n");
    let r = Refs::load(t.root()).unwrap();
    assert!(r.stashes[0].message.contains("Cambios de b"));
    ops::switch(t.root(), "b", false).unwrap();
    ops::stash_pop(t.root(), &r.stashes[0].sha).unwrap();
    assert_eq!(t.get("f"), "sucio\n");
}

#[test]
fn stash_takes_new_files_and_gives_them_back() {
    let t = T::with(&[("f", "1\n"), ("borrado", "x\n")]);
    t.put("f", "2\n");
    t.put("carpeta/nuevo [a]*.txt", "n\n");
    std::fs::remove_file(t.root().join("borrado")).unwrap();
    let before = t.status().files;
    ops::stash_push(t.root(), "todo").unwrap();
    assert!(t.status().files.is_empty(), "{:?}", t.status().files);
    ops::stash_pop_last(t.root()).unwrap();
    assert_eq!(t.status().files, before);
    assert!(Refs::load(t.root()).unwrap().stashes.is_empty());
}

#[test]
fn remote_round_trip() {
    let a = T::with(&[("f", "1\n")]);
    let bare: PathBuf = a.dir.path().canonicalize().unwrap().join("remoto.git");
    cmd::write(a.root(), &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]).unwrap();
    a.git(&["remote", "add", "origin", bare.to_str().unwrap()]);
    let quiet = |_| {};
    let up = |force, upstream| Push { remote: "origin", branch: "main", upstream, force };
    ops::push(a.root(), &up(false, None), &Cancel::default(), quiet).unwrap();
    assert!(a.status().published());

    let dest = a.dir.path().canonicalize().unwrap().join("copia");
    ops::clone(bare.to_str().unwrap(), &dest, &Cancel::default(), quiet).unwrap();
    configure(&dest);
    let b = T { repo: RepoInfo::open(&dest).unwrap(), dir: tempfile::tempdir().unwrap() };
    b.put("g", "desde b\n");
    b.commit_all("b");
    assert_eq!(history::unpushed(b.root()).len(), 1);
    ops::push(b.root(), &up(false, Some("origin/main")), &Cancel::default(), quiet).unwrap();

    // Historias que divergen: enviar falla con explicación, traer fusiona.
    a.put("h", "desde a\n");
    a.commit_all("a");
    let e = ops::push(a.root(), &up(false, Some("origin/main")), &Cancel::default(), quiet).unwrap_err();
    assert!(e.friendly().unwrap().contains("Trae"), "{}", e.detail);
    ops::fetch(a.root(), "origin", &Cancel::default(), quiet).unwrap();
    assert_eq!((a.status().ahead, a.status().behind), (1, 1));
    ops::pull(a.root(), &Cancel::default(), quiet).unwrap();
    assert_eq!((a.status().ahead, a.status().behind), (2, 0));
    ops::push(a.root(), &up(false, Some("origin/main")), &Cancel::default(), quiet).unwrap();
    assert_eq!(a.status().ahead, 0);

    // Rama remota sin copia local.
    b.git(&["push", "-q", "origin", "main:refs/heads/tema"]);
    ops::fetch(a.root(), "origin", &Cancel::default(), quiet).unwrap();
    let r = Refs::load(a.root()).unwrap();
    assert_eq!(r.remote_only.iter().map(|&i| r.branches[i].name.as_str()).collect::<Vec<_>>(), ["origin/tema"]);
    ops::switch(a.root(), "origin/tema", true).unwrap();
    assert_eq!(a.status().upstream.as_deref(), Some("origin/tema"));
}

#[test]
fn drafts_are_found_by_identity_not_position() {
    let t = T::with(&[("f", "1\n")]);
    t.put("f", "A\n");
    ops::stash_push(t.root(), "A").unwrap();
    let a = Refs::load(t.root()).unwrap().stashes[0].clone();
    // Otro programa guarda uno nuevo: el de antes pasa a ser el segundo.
    t.put("f", "B\n");
    ops::stash_push(t.root(), "B").unwrap();
    ops::stash_drop(t.root(), &a.sha).unwrap();
    let left = Refs::load(t.root()).unwrap().stashes;
    assert!(left.len() == 1 && left[0].message.ends_with("B"), "{left:?}");
    assert!(ops::stash_drop(t.root(), &a.sha).unwrap_err().detail.contains("ya no existe"));
    ops::stash_pop(t.root(), &left[0].sha).unwrap();
    assert_eq!(t.get("f"), "B\n");
}

#[test]
fn windows_line_endings_in_a_new_file() {
    for mode in ["input", "true"] {
        let t = T::with(&[("f", "1\n")]);
        t.git(&["config", "core.autocrlf", mode]);
        t.put("nuevo", "a\r\nb\r\nc\r\n");
        let d = t.diff("nuevo");
        assert_eq!(d.added, 3, "{mode}");
        let sel: Vec<bool> = (0..d.lines.len()).map(|i| d.text(i).trim_end() == "b").collect();
        t.commit(vec![], vec![patch::build(&d, &sel, Direction::Stage).unwrap()], "parte");
        assert_eq!(t.head("nuevo").trim_end(), "b", "{mode}");
    }
    let t = T::with(&[("f", "1\n")]);
    let gone = FileChange { path: "no existe".into(), orig: None, kind: FileKind::New, untracked: true, submodule: false };
    assert!(diff::worktree(t.root(), &gone, false, Options::default()).is_err(), "un error de verdad se sigue viendo");
}

#[test]
fn credentials_only_in_what_is_added() {
    let pw = format!("Clav3{}", "Segura");
    let line = format!("password: '{pw}'\n");
    let t = T::with(&[("viejo.ts", &format!("{line}x\n")), ("limpio.ts", "x\n")]);
    t.put("viejo.ts", &format!("{line}x\ny\n"));
    t.put("limpio.ts", &format!("x\n{line}z\n"));
    t.put("nuevo.mjs", &format!("a\nb\n{line}"));
    t.put(".env", "A=1\n");
    t.put("bin.dat", &format!("\0{line}"));
    let files = t.status().files;
    let found = secrets::scan(t.root(), false, &Target { files, parts: vec![] });
    let got: Vec<_> = found.iter().map(|f| (f.path.as_str(), f.line)).collect();
    assert_eq!(got, [(".env", 0), ("limpio.ts", 2), ("nuevo.mjs", 3)]);
    // Si esa línea no se eligió para el commit, no hay nada que avisar.
    let d = std::sync::Arc::new(t.diff("limpio.ts"));
    let only = |s: &str| (0..d.lines.len()).map(|i| d.text(i) == s).collect::<Vec<_>>();
    let part = |sel| secrets::scan(t.root(), false, &Target { files: vec![], parts: vec![("limpio.ts".into(), d.clone(), sel)] });
    assert!(part(only("z")).is_empty());
    assert_eq!(part(only(line.trim_end())).len(), 1);
}

#[test]
fn draft_of_some_files_leaves_the_rest() {
    let t = T::with(&[("a", "1\n"), ("b", "1\n"), ("sin tocar", "x\n"), ("borrado", "1\n")]);
    t.put("a", "2\n");
    t.put("b", "2\n");
    t.put("nuevo [1]*.txt", "n\n");
    t.put("otro nuevo", "o\n");
    std::fs::remove_file(t.root().join("borrado")).unwrap();
    let before = t.status().files;
    let pick: Vec<_> = before.iter().filter(|f| ["a", "nuevo [1]*.txt", "borrado"].contains(&f.path.as_str())).cloned().collect();
    ops::stash_files(t.root(), &pick, "parte").unwrap();
    let left: Vec<_> = t.status().files.into_iter().map(|f| f.path).collect();
    assert_eq!(left, ["b", "otro nuevo"]);
    assert_eq!((t.get("a").as_str(), t.get("b").as_str()), ("1\n", "2\n"));
    ops::stash_pop_last(t.root()).unwrap();
    assert_eq!(t.status().files, before);
}

#[test]
fn incoming_is_only_a_preview() {
    let a = T::with(&[("choca", "1\n"), ("libre", "1\n")]);
    let bare = a.dir.path().canonicalize().unwrap().join("r.git");
    a.git(&["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
    assert!(history::incoming(a.root()).unwrap().commits.is_empty(), "sin remoto");
    a.git(&["remote", "add", "origin", bare.to_str().unwrap()]);
    a.git(&["push", "-q", "-u", "origin", "main"]);
    a.put("choca", "remoto\n");
    a.commit_all("uno");
    a.put("libre", "2\n");
    a.put("nuevo ñ", "n\n");
    a.commit_all("dos");
    a.git(&["push", "-q"]);
    a.git(&["reset", "-q", "--hard", "HEAD~2"]);
    assert!(history::incoming_conflicts(a.root()).unwrap().is_empty());
    a.put("choca", "local\n");
    a.commit_all("local");
    let before = a.status();

    let p = history::incoming(a.root()).unwrap();
    assert_eq!(p.commits.iter().map(|c| &*c.subject).collect::<Vec<_>>(), ["dos", "uno"]);
    let d = history::incoming_detail(a.root()).unwrap();
    // Lo mío no figura como si el remoto lo deshiciera.
    assert_eq!(d.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["choca", "libre", "nuevo ñ"]);
    let x = diff::commit(a.root(), d.parent.as_deref(), &d.rev, "choca", None, Options::default()).unwrap();
    assert_eq!((x.text(1), x.text(2)), ("1", "remoto"));
    assert_eq!(history::incoming_conflicts(a.root()).unwrap(), ["choca"]);
    assert_eq!(a.status(), before, "nada cambió");
    assert_eq!(a.get("libre"), "1\n");
}

#[test]
fn cancelled_operation_reports_it() {
    let t = T::with(&[("f", "1\n")]);
    let c = Cancel::default();
    c.cancel();
    assert!(ops::fetch(t.root(), "origin", &c, |_| {}).unwrap_err().cancelled);
}

#[test]
fn history_detail_diff_and_search() {
    let t = T::with(&[("a.rs", "fn a() {}\n"), ("img", "x\0y")]);
    t.git(&["mv", "a.rs", "b.rs"]);
    t.put("b.rs", "fn a() {}\nfn b() {}\n");
    t.put("img", "x\0z");
    t.commit_all("Renombra módulo");
    let p = history::page(t.root(), "HEAD", 0, Default::default()).unwrap();
    assert!(p.complete);
    let c = &p.commits[0];
    assert_eq!(c.refs[0], history::Label::Head("main".into()));
    let d = history::detail(t.root(), &c.sha).unwrap();
    assert_eq!(d.message, "Renombra módulo");
    let f = &d.files[0];
    assert_eq!((f.path.as_str(), f.orig.as_deref(), f.kind, f.added), ("b.rs", Some("a.rs"), FileKind::Renamed, Some(1)));
    assert_eq!(d.files[1].added, None, "binario");
    let o = Options::default();
    let x = diff::commit(t.root(), d.parent.as_deref(), &d.sha, &f.path, f.orig.as_deref(), o).unwrap();
    assert_eq!((x.added, x.deleted), (1, 0));
    assert!(diff::commit(t.root(), d.parent.as_deref(), &d.sha, "img", None, o).unwrap().binary);
    let root = history::detail(t.root(), &p.commits[1].sha).unwrap();
    assert_eq!((root.parent.clone(), root.files.len()), (None, 2));
    assert_eq!(diff::commit(t.root(), None, &root.sha, "a.rs", None, o).unwrap().added, 1);
    assert_eq!(history::search(t.root(), "HEAD", "MÓDULO").unwrap().commits.len(), 1);
    assert_eq!(history::search(t.root(), "HEAD", &c.sha[..6]).unwrap().commits.len(), 1);
    ops::revert(t.root(), &c.sha, false).unwrap();
    assert!(t.root().join("a.rs").exists());
}

#[test]
fn urls() {
    for u in ["git@github.com:a/b.git", "https://github.com/a/b.git", "ssh://git@github.com/a/b", "https://x@github.com/a/b/"] {
        assert_eq!(refs::web_url(u).as_deref(), Some("https://github.com/a/b"), "{u}");
    }
    assert_eq!(refs::web_url("/tmp/x.git"), None);
    assert_eq!(refs::expand_clone_url("a/b"), "https://github.com/a/b.git");
    assert_eq!(refs::expand_clone_url("git@h.com:a/b"), "git@h.com:a/b");
    assert_eq!(refs::clone_dir_name("git@h.com:a/b.git"), "b");
}

#[test]
fn addresses_are_kept_without_their_password() {
    for (url, want) in [
        ("https://ana:clave@github.com/a/b.git", "https://github.com/a/b.git"),
        ("https://token@github.com/a/b", "https://github.com/a/b"),
        ("https://github.com/a/b@c", "https://github.com/a/b@c"),
        ("ssh://git:clave@host.com:22/a", "ssh://git@host.com:22/a"),
        ("git@github.com:a/b.git", "git@github.com:a/b.git"),
        ("/tmp/a@b", "/tmp/a@b"),
    ] {
        assert_eq!(refs::without_password(url), want);
    }
}

#[test]
fn progress_lines() {
    let p = cmd::parse_progress("Receiving objects:  45% (45/100), 1.2 MiB");
    assert_eq!((p.text.as_str(), p.fraction), ("Descargando", Some(0.45)));
    assert_eq!(cmd::parse_progress("Cloning into 'x'...").fraction, None);
}

#[test]
fn pairs_lines_only_when_counts_match() {
    let t = T::with(&[("f", "a\nb\nc\nd\ne\n")]);
    t.put("f", "A\nB\nc\nD\nD2\ne\n");
    let d = t.diff("f");
    let find = |s: &str| (0..d.lines.len()).find(|&i| d.text(i) == s).unwrap();
    assert_eq!((d.pair(find("a")), d.pair(find("B"))), (Some(find("A")), Some(find("b"))));
    assert_eq!((d.pair(find("d")), d.pair(find("c"))), (None, None));
}

#[test]
fn intraline() {
    assert_eq!(diff::changed_span("let a = 1;", "let a = 22;"), Some(8..9));
    assert_eq!(diff::changed_span("ñá", "ñé"), Some(2..4));
    assert_eq!(diff::changed_span("abc", "xyz"), None);
}

#[test]
fn a_draft_can_be_seen_with_its_new_files() {
    let t = T::with(&[("a.txt", "uno\n")]);
    t.put("a.txt", "dos\n");
    t.put("nuevo.txt", "hola\n");
    ops::stash_push(t.root(), "a medias").unwrap();
    let st = Refs::load(t.root()).unwrap().stashes.remove(0);
    assert_eq!(st.name(), "a medias");

    let d = history::stash_detail(t.root(), &st.sha).unwrap();
    let names: Vec<&str> = d.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(names, ["a.txt", "nuevo.txt"]);
    let text = |p: &str| {
        let (from, to) = d.between(p);
        diff::commit(t.root(), from, &to, p, None, Options::default()).unwrap().patch()
    };
    assert!(text("a.txt").contains("-uno\n+dos\n") && text("nuevo.txt").contains("+hola\n"));
    // Verlo no lo recupera.
    assert!(status::load(&t.repo).unwrap().files.is_empty());
}

#[test]
fn a_merge_says_what_is_left() {
    let t = T::with(&[("a.txt", "base\n")]);
    ops::create_branch(t.root(), "otra", None).unwrap();
    t.put("a.txt", "otra\n");
    cmd::write(t.root(), &["commit", "-qam", "otra"]).unwrap();
    ops::switch(t.root(), "main", false).unwrap();
    t.put("a.txt", "main\n");
    cmd::write(t.root(), &["commit", "-qam", "main"]).unwrap();
    assert!(ops::merge(t.root(), "otra").is_err());
    assert_eq!(status::load(&t.repo).unwrap().unresolved, ["a.txt"]);
    // Editado a mano: git aún lo da por conflicto, pero ya no falta nada.
    t.put("a.txt", "las dos\n");
    let st = status::load(&t.repo).unwrap();
    assert!(st.conflicts() == 1 && st.unresolved.is_empty());
}
