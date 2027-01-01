//! The window of the studio, as a browser and as a stranger's web page would talk to it.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};

struct Studio {
    run: Child,
    at: String,
}

impl Drop for Studio {
    fn drop(&mut self) {
        let _ = self.run.kill();
        let _ = self.run.wait();
    }
}

impl Studio {
    fn open(args: &[&str]) -> Self {
        Self::open_plain(&[args, &["--port", "0", "--no-gpu"]].concat())
    }

    fn open_plain(args: &[&str]) -> Self {
        let mut run = Command::new(env!("CARGO_BIN_EXE_engine3d"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        let mut err = BufReader::new(run.stderr.take().unwrap());
        err.read_line(&mut line).unwrap();
        let at = line.trim().strip_prefix("studio: http://").expect(&line);
        let at = at.trim_end_matches('/').to_owned();
        std::thread::spawn(move || err.read_to_end(&mut Vec::new()));
        Self { run, at }
    }

    /// Sends a request with these lines on top; what comes back: number, head, rest.
    fn ask(&self, what: &str, head: &[&str], body: &str) -> (u16, String, Vec<u8>) {
        let mut c = TcpStream::connect(&self.at).unwrap();
        let head: String = head.iter().map(|h| format!("{h}\r\n")).collect();
        write!(
            c,
            "{what} HTTP/1.1\r\n{head}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut all = Vec::new();
        c.read_to_end(&mut all).unwrap();
        let end = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8(all[..end].to_vec()).unwrap();
        let code = head.split(' ').nth(1).unwrap().parse().unwrap();
        (code, head, all[end + 4..].to_vec())
    }

    fn get(&self, path: &str) -> (u16, String) {
        let host = format!("Host: {}", self.at);
        let (code, _, body) = self.ask(&format!("GET {path}"), &[&host], "");
        (code, String::from_utf8_lossy(&body).into_owned())
    }

    fn apply(&self, body: &str) -> (u16, String) {
        let host = format!("Host: {}", self.at);
        let (code, _, body) = self.ask(
            "POST /apply",
            &[&host, "Content-Type: application/json"],
            body,
        );
        (code, String::from_utf8_lossy(&body).into_owned())
    }
}

const BOX: &str = r##"{"version":1,"scene":"s","ops":[{"op":"mesh.box","id":"b","size":[1,1,1]},{"op":"material.create","id":"red","base_color":"#c02020"},{"op":"node.create","id":"crate","mesh":"b","material":"red"},{"op":"light.point","id":"lamp","position":[0,3,0]}]}"##;

#[test]
fn a_scene_is_built_seen_and_changed_through_the_window() {
    let s = Studio::open(&["studio"]);
    let (code, page) = s.get("/");
    assert!(code == 200 && page.contains("engine3d studio"), "{page}");
    for (file, holds) in [("/studio.css", "#stage"), ("/studio.js", "listen()")] {
        let (code, text) = s.get(file);
        assert!(code == 200 && text.contains(holds), "{file}");
    }
    let (code, said) = s.apply(BOX);
    assert!(code == 200 && said.contains(r#""ok":true"#), "{said}");
    let (_, news) = s.get("/news?scene=s&log=0&since=");
    assert!(news.contains(r#""s":1"#), "{news}");
    assert!(news.contains("node.create"), "{news}");
    let (_, scene) = s.get("/scene?scene=s");
    for holds in [r#""crate""#, r#""lamp""#, r#""red""#] {
        assert!(scene.contains(holds), "{holds}: {scene}");
    }
    let (code, view) = s.get("/view?scene=s&preset=studio");
    assert!(code == 200 && view.contains("window.studio = api"), "view");
    let move_it = r#"{"version":1,"scene":"s","ops":[{"op":"node.update","id":"crate","translation":[2,0,0]}]}"#;
    assert!(s.apply(move_it).1.contains(r#""ok":true"#));
    let (_, recipe) = s.get("/recipe?scene=s");
    assert_eq!(recipe.lines().count(), 3, "{recipe}"); // the header, and two requests
    let (_, bad) = s.apply(r#"{"version":1,"scene":"s","ops":[{"op":"mesh.boxx","id":"q"}]}"#);
    assert!(
        bad.contains("there is no op `mesh.boxx`") && bad.contains("There is: mesh.box"),
        "{bad}"
    );
    assert_eq!(s.get("/nothing").0, 404);
    assert_eq!(s.get("/artifact/nothing").0, 404);
}

/// Any page open in the same browser can send requests to this machine; none of them is let in.
#[test]
fn strange_pages_are_kept_out() {
    let s = Studio::open(&["studio"]);
    let host = format!("Host: {}", s.at);
    let json = "Content-Type: application/json";
    let ask = |head: &[&str]| s.ask("POST /apply", head, BOX).0;
    assert_eq!(ask(&[&host, json, "Origin: http://evil.example"]), 403);
    assert_eq!(ask(&[&host, json, "Origin: null"]), 403);
    assert_eq!(ask(&["Host: evil.example", json]), 403); // a name that was made to lead here
    assert_eq!(ask(&[json]), 403);
    assert!((400..500).contains(&ask(&[&host, "Content-Type: text/plain"])));
    assert_eq!(
        s.ask("GET /scene?scene=s", &["Host: evil.example"], "").0,
        403
    );
    let own = format!("Origin: http://{}", s.at);
    let (code, head, _) = s.ask("POST /apply", &[&host, json, &own], BOX);
    assert_eq!(code, 200);
    assert!(!head.to_lowercase().contains("access-control"), "{head}");
}

/// What an agent does through `serve` is seen in the window, and the other way round.
#[test]
fn the_window_shows_what_an_agent_does() {
    let mut s = Studio::open(&["serve", "--studio"]);
    let mut to = s.run.stdin.take().unwrap();
    let mut from = BufReader::new(s.run.stdout.take().unwrap());
    let mut line = String::new();
    writeln!(to, "{BOX}").unwrap();
    from.read_line(&mut line).unwrap();
    assert!(line.contains(r#""ok":true"#), "{line}");
    assert!(s.get("/scene?scene=s").1.contains(r#""crate""#));
    let person =
        r#"{"version":1,"scene":"s","ops":[{"op":"node.update","id":"crate","visible":false}]}"#;
    assert!(s.apply(person).1.contains(r#""revision":2"#));
}

/// An agent is told where its user can watch; a second agent gets a window of its own.
#[test]
fn agents_know_the_address_of_their_window() {
    let hello = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#;
    let mut all = Vec::new();
    for _ in 0..2 {
        let mut s = Studio::open_plain(&["mcp", "--studio", "--no-gpu"]);
        let mut to = s.run.stdin.take().unwrap();
        let mut line = String::new();
        writeln!(to, "{hello}").unwrap();
        BufReader::new(s.run.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert!(line.contains(&format!("http://{}/", s.at)), "{line}");
        all.push((s, to));
    }
    assert_ne!(all[0].0.at, all[1].0.at);
}
