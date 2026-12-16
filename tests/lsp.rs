//! The language server, spoken to over an in-memory connection.
#![cfg(feature = "lsp")]

use std::time::Duration;

use lsp_server::{Connection, Message, Notification, Request, RequestId};
use serde_json::{Value, json};

struct Client {
    connection: Connection,
    next_id: i32,
}

impl Client {
    fn send_request(&mut self, method: &str, params: Value) -> RequestId {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        let request = Request::new(id.clone(), method.to_string(), params);
        self.connection
            .sender
            .send(Message::Request(request))
            .unwrap();
        id
    }

    fn notify(&self, method: &str, params: Value) {
        let n = Notification::new(method.to_string(), params);
        self.connection
            .sender
            .send(Message::Notification(n))
            .unwrap();
    }

    fn next_message(&self) -> Message {
        self.connection
            .receiver
            .recv_timeout(Duration::from_secs(10))
            .expect("a message")
    }

    /// The result of the next response (which must be for `id`).
    fn result(&self, id: &RequestId) -> Value {
        match self.next_message() {
            Message::Response(r) => {
                assert_eq!(&r.id, id);
                r.response_result
                    .unwrap_or_else(|e| panic!("error response: {e:?}"))
            }
            other => panic!("expected a response, got {other:?}"),
        }
    }

    fn error_code(&self, id: &RequestId) -> i32 {
        match self.next_message() {
            Message::Response(r) => {
                assert_eq!(&r.id, id);
                r.response_result.expect_err("an error").code
            }
            other => panic!("expected a response, got {other:?}"),
        }
    }

    /// The next published diagnostics: (uri, diagnostics).
    fn diagnostics(&self) -> (String, Vec<Value>) {
        match self.next_message() {
            Message::Notification(n) => {
                assert_eq!(n.method, "textDocument/publishDiagnostics");
                let uri = n.params["uri"].as_str().unwrap().to_string();
                (uri, n.params["diagnostics"].as_array().unwrap().clone())
            }
            other => panic!("expected diagnostics, got {other:?}"),
        }
    }
}

fn doc(uri: &str) -> Value {
    json!({ "uri": uri })
}

#[test]
fn a_whole_session() {
    let (server_side, client_side) = Connection::memory();
    let server = std::thread::spawn(move || as65c816::lsp::serve(&server_side));
    let mut client = Client {
        connection: client_side,
        next_id: 0,
    };

    // Start up.
    let id = client.send_request("initialize", json!({ "capabilities": {} }));
    let init = client.result(&id);
    assert_eq!(init["capabilities"]["documentFormattingProvider"], true);
    assert_eq!(init["capabilities"]["textDocumentSync"], 1);
    assert_eq!(init["capabilities"]["documentSymbolProvider"], true);
    assert_eq!(init["capabilities"]["definitionProvider"], true);
    assert!(init["capabilities"]["completionProvider"].is_object());
    assert_eq!(init["capabilities"]["referencesProvider"], true);
    assert_eq!(init["capabilities"]["hoverProvider"], true);
    assert_eq!(
        init["capabilities"]["renameProvider"]["prepareProvider"],
        true
    );
    client.notify("initialized", json!({}));

    // Open a file with a mistake: it is reported.
    let uri = "file:///no/such/dir/a.s";
    let text = ".macro m a\n lda #a\n.endm\nstart: LDA nowhere\n m 1\n jmp start\n";
    client.notify(
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": uri, "languageId": "as65c816", "version": 1, "text": text } }),
    );
    let (published, list) = client.diagnostics();
    assert_eq!(published, uri);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["code"], "E0011");
    assert_eq!(list[0]["message"], "undefined symbol `nowhere`");
    assert_eq!(list[0]["source"], "as65c816");
    assert_eq!(list[0]["severity"], 1); // an error
    assert_eq!(
        list[0]["range"]["start"],
        json!({ "line": 3, "character": 7 })
    );

    // Outline, definition, completion and formatting.
    let id = client.send_request(
        "textDocument/documentSymbol",
        json!({ "textDocument": doc(uri) }),
    );
    let symbols = client.result(&id);
    let names: Vec<&str> = symbols
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["m", "start"]);
    // The range is the whole line, without trailing blanks; the selection is the name.
    let start = &symbols[1];
    assert_eq!(
        start["range"],
        json!({ "start": { "line": 3, "character": 0 }, "end": { "line": 3, "character": 18 } })
    );
    assert_eq!(
        start["selectionRange"],
        json!({ "start": { "line": 3, "character": 0 }, "end": { "line": 3, "character": 5 } })
    );

    let id = client.send_request(
        "textDocument/definition",
        json!({ "textDocument": doc(uri), "position": { "line": 5, "character": 6 } }),
    );
    let found = client.result(&id);
    assert_eq!(found["uri"], uri);
    assert_eq!(found["range"]["start"]["line"], 3);

    // References, with and without the definition; hover; rename.
    let at_start = json!({ "line": 5, "character": 6 });
    let id = client.send_request(
        "textDocument/references",
        json!({ "textDocument": doc(uri), "position": at_start, "context": { "includeDeclaration": true } }),
    );
    let lines: Vec<u64> = client
        .result(&id)
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["range"]["start"]["line"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, [3, 5]);
    let id = client.send_request(
        "textDocument/references",
        json!({ "textDocument": doc(uri), "position": at_start, "context": { "includeDeclaration": false } }),
    );
    assert_eq!(client.result(&id).as_array().unwrap().len(), 1);

    let id = client.send_request(
        "textDocument/hover",
        json!({ "textDocument": doc(uri), "position": at_start }),
    );
    let hover = client.result(&id);
    let shown = hover["contents"]["value"].as_str().unwrap();
    assert!(
        shown.contains("label `start` (line 4)") && shown.contains("start: LDA nowhere"),
        "{shown}"
    );
    let id = client.send_request(
        "textDocument/hover",
        json!({ "textDocument": doc(uri), "position": { "line": 3, "character": 8 } }),
    );
    let hover = client.result(&id);
    assert!(
        hover["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("| `lda #imm` | `$A9` | 2\u{2013}3 |")
    );
    let id = client.send_request(
        "textDocument/hover",
        json!({ "textDocument": doc(uri), "position": { "line": 2, "character": 1 } }),
    );
    assert!(client.result(&id).is_null()); // `.endm` has no entry

    let id = client.send_request(
        "textDocument/prepareRename",
        json!({ "textDocument": doc(uri), "position": at_start }),
    );
    assert_eq!(
        client.result(&id),
        json!({ "start": { "line": 5, "character": 5 }, "end": { "line": 5, "character": 10 } })
    );
    let id = client.send_request(
        "textDocument/rename",
        json!({ "textDocument": doc(uri), "position": at_start, "newName": "begin" }),
    );
    let edits = client.result(&id);
    let edits = edits["changes"][uri].as_array().unwrap();
    assert_eq!(edits.len(), 2);
    assert!(edits.iter().all(|e| e["newText"] == "begin"));
    // Refused names come back as an error the editor can show.
    for bad in ["lda", "9lives", "has space", "@local", "m"] {
        let id = client.send_request(
            "textDocument/rename",
            json!({ "textDocument": doc(uri), "position": at_start, "newName": bad }),
        );
        assert_eq!(client.error_code(&id), -32803, "{bad}");
    }

    let id = client.send_request(
        "textDocument/completion",
        json!({ "textDocument": doc(uri), "position": { "line": 0, "character": 0 } }),
    );
    let items = client.result(&id);
    assert!(
        items
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["label"] == "start")
    );

    let id = client.send_request(
        "textDocument/formatting",
        json!({ "textDocument": doc(uri), "options": { "tabSize": 4, "insertSpaces": true } }),
    );
    let edits = client.result(&id);
    assert_eq!(edits.as_array().unwrap().len(), 1);
    assert!(
        edits[0]["newText"]
            .as_str()
            .unwrap()
            .contains("start: lda nowhere")
    );

    // Unknown documents give null; unknown methods an error.
    let id = client.send_request(
        "textDocument/formatting",
        json!({ "textDocument": doc("file:///other.s"), "options": { "tabSize": 4, "insertSpaces": true } }),
    );
    assert_eq!(client.result(&id), Value::Null);
    // Parameters that do not make sense get an error, and the server carries on.
    let id = client.send_request("textDocument/formatting", json!({ "nonsense": true }));
    assert_eq!(client.error_code(&id), -32602);
    client.notify("textDocument/didOpen", json!({ "nonsense": true }));
    let id = client.send_request("textDocument/codeLens", json!({}));
    assert_eq!(client.error_code(&id), -32601);

    // Fix the mistake: the diagnostics clear.
    client.notify(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": uri, "version": 2 }, "contentChanges": [ { "text": " nop\n" } ] }),
    );
    let (published, list) = client.diagnostics();
    assert_eq!((published.as_str(), list.len()), (uri, 0));

    // Close: cleared again; nothing breaks on unrelated notifications.
    client.notify("$/unknownNotification", json!({}));
    client.notify("textDocument/didClose", json!({ "textDocument": doc(uri) }));
    let (published, list) = client.diagnostics();
    assert_eq!((published.as_str(), list.len()), (uri, 0));

    // Shut down.
    let id = client.send_request("shutdown", Value::Null);
    assert_eq!(client.result(&id), Value::Null);
    client.notify("exit", Value::Null);
    server.join().unwrap().unwrap();
}

#[test]
fn a_client_that_goes_away_ends_the_server_quietly() {
    let (server_side, client_side) = Connection::memory();
    let server = std::thread::spawn(move || as65c816::lsp::serve(&server_side));
    let client = Client {
        connection: client_side,
        next_id: 0,
    };
    let mut client = client;
    let id = client.send_request("initialize", json!({ "capabilities": {} }));
    client.result(&id);
    client.notify("initialized", json!({}));
    drop(client);
    assert!(server.join().unwrap().is_ok());
}

#[test]
fn bad_input_never_stops_the_server() {
    let (server_side, client_side) = Connection::memory();
    let server = std::thread::spawn(move || as65c816::lsp::serve(&server_side));
    let mut client = Client {
        connection: client_side,
        next_id: 0,
    };
    let id = client.send_request("initialize", json!({ "capabilities": {} }));
    client.result(&id);
    client.notify("initialized", json!({}));

    // Every request and notification with nonsense parameters.
    for method in [
        "textDocument/documentSymbol",
        "textDocument/definition",
        "textDocument/completion",
        "textDocument/formatting",
        "textDocument/references",
        "textDocument/hover",
        "textDocument/prepareRename",
        "textDocument/rename",
    ] {
        let id = client.send_request(method, json!({ "nonsense": 1 }));
        assert_eq!(client.error_code(&id), -32602, "{method}");
    }
    for method in [
        "textDocument/didOpen",
        "textDocument/didChange",
        "textDocument/didClose",
    ] {
        client.notify(method, json!({ "nonsense": 1 }));
    }
    // A response from the client (to something we never asked) is ignored.
    client
        .connection
        .sender
        .send(Message::Response(lsp_server::Response::new_ok(
            RequestId::from(99),
            Value::Null,
        )))
        .unwrap();
    // Documents that are not files are ignored.
    client.notify(
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": "untitled:Untitled-1", "languageId": "x", "version": 1, "text": "nop" } }),
    );
    client.notify(
        "textDocument/didClose",
        json!({ "textDocument": doc("untitled:Untitled-1") }),
    );

    // Still alive, and with constants in the completions.
    let uri = "file:///no/such/dir/c.s";
    client.notify(
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": uri, "languageId": "x", "version": 1, "text": "limit = 5\n" } }),
    );
    let (_, list) = client.diagnostics();
    assert!(list.is_empty());
    let id = client.send_request(
        "textDocument/completion",
        json!({ "textDocument": doc(uri), "position": { "line": 0, "character": 0 } }),
    );
    let items = client.result(&id);
    let limit = items
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["label"] == "limit")
        .unwrap();
    assert_eq!(limit["kind"], 21); // a constant

    let id = client.send_request("shutdown", Value::Null);
    client.result(&id);
    client.notify("exit", Value::Null);
    server.join().unwrap().unwrap();
}

#[test]
fn diagnostics_in_an_included_file_are_cleared_when_it_is_no_longer_included() {
    let (server_side, client_side) = Connection::memory();
    let server = std::thread::spawn(move || as65c816::lsp::serve(&server_side));
    let mut client = Client {
        connection: client_side,
        next_id: 0,
    };
    let id = client.send_request("initialize", json!({ "capabilities": {} }));
    client.result(&id);
    client.notify("initialized", json!({}));

    let (main, inc) = ("file:///no/such/dir/main.s", "file:///no/such/dir/inc.s");
    let open = |uri: &str, text: &str| json!({ "textDocument": { "uri": uri, "languageId": "x", "version": 1, "text": text } });
    client.notify("textDocument/didOpen", open(inc, " lda nowhere\n"));
    let (uri, list) = client.diagnostics();
    assert_eq!((uri.as_str(), list.len()), (inc, 1));

    // Opening the includer reports the included file's error too: two publications.
    client.notify("textDocument/didOpen", open(main, " .include \"inc.s\"\n"));
    let mut seen = std::collections::HashMap::new();
    for _ in 0..2 {
        let (uri, list) = client.diagnostics();
        seen.insert(uri, list.len());
    }
    assert_eq!((seen[main], seen[inc]), (0, 1));

    // Stop including it: the stale error on the included file is withdrawn.
    client.notify(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": main, "version": 2 }, "contentChanges": [ { "text": " nop\n" } ] }),
    );
    let mut seen = std::collections::HashMap::new();
    for _ in 0..2 {
        let (uri, list) = client.diagnostics();
        seen.insert(uri, list.len());
    }
    assert_eq!((seen[main], seen[inc]), (0, 0));

    let id = client.send_request("shutdown", Value::Null);
    client.result(&id);
    client.notify("exit", Value::Null);
    server.join().unwrap().unwrap();
}

#[test]
fn local_labels_belong_to_the_last_global_label_even_with_constants_between() {
    use as65c816::lsp::definition;
    use lsp_types::Position;
    let text = "first:\n@a: nop\nlimit = 3\n@b: nop\n bra @b\nsecond:\n@b: nop\n bra @b\n";
    let at = |line, character| Position { line, character };
    // `bra @b` under `first:` goes to the first `@b`, and under `second:` to the second.
    let found = definition(text, at(4, 6)).expect("a definition");
    assert_eq!(found.start.line, 3);
    let found = definition(text, at(7, 6)).expect("a definition");
    assert_eq!(found.start.line, 6);
    // Constants and macros are found by name, wherever they are.
    let text = "limit = 3\n lda #limit\n";
    assert_eq!(
        definition(text, at(1, 8)).expect("a constant").start.line,
        0
    );
}

#[test]
fn references_and_rename_follow_scopes_and_macros() {
    use as65c816::lsp::{hover, prepare_rename, references, rename};
    use lsp_types::Position;
    let text = "first:\n@a: bra @a\nsecond:\n@a: bra @a\n jmp first\n.macro Mac x\n nop\n.endm\n mac 1\n .mac 2\nlimit = 3\n lda #limit\n lda $10,x\nx: nop\n";
    let at = |line, character| Position { line, character };
    let lines = |ranges: Vec<lsp_types::Range>| -> Vec<u32> {
        ranges.iter().map(|r| r.start.line).collect()
    };
    // A `@local` is private to its global label.
    assert_eq!(lines(references(text, at(1, 10), true)), [1, 1]);
    assert_eq!(lines(references(text, at(3, 10), true)), [3, 3]);
    // A macro is found in any case, and as `.name`; the dot is not part of the name.
    let found = references(text, at(8, 2), true);
    assert_eq!(lines(found.clone()), [5, 8, 9]);
    assert_eq!(found[2].start.character, 2);
    // A register `,x` is not a use of the label `x`.
    assert_eq!(lines(references(text, at(13, 0), true)), [13]);
    // Rename a macro: all its uses, keeping the dot.
    let edits = rename(text, at(8, 2), "Other").unwrap();
    assert_eq!(edits.len(), 3);
    assert!(edits.iter().all(|e| e.new_text == "Other"));
    // A local keeps its `@`, and must stay local.
    assert_eq!(rename(text, at(1, 10), "@b").unwrap().len(), 2);
    assert!(rename(text, at(1, 10), "b").is_err());
    // Names that are taken, and names that are not names.
    assert!(
        rename(text, at(4, 6), "second")
            .unwrap_err()
            .contains("already defined")
    );
    assert!(
        rename(text, at(4, 6), "nop")
            .unwrap_err()
            .contains("instruction")
    );
    assert!(rename(text, at(4, 6), "").is_err());
    assert!(rename(text, at(0, 20), "y").is_err()); // nothing there
    assert_eq!(prepare_rename(text, at(0, 20)), None);
    // Hover: a constant shows its line; a directive its meaning; nothing else.
    let shown = |h: Option<lsp_types::Hover>| match h.map(|h| h.contents) {
        Some(lsp_types::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    assert!(shown(hover(text, at(11, 8))).contains("constant `limit`"));
    assert!(shown(hover(text, at(5, 8))).contains("macro `Mac`"));
    assert!(hover("  .org $8000\n", at(0, 3)).is_some());
    assert!(hover("  .nonsense\n", at(0, 3)).is_none());
    assert!(hover("  lda 5\n", at(0, 7)).is_none());
}

#[test]
fn an_included_file_is_assembled_from_the_projects_entry() {
    let dir = std::env::temp_dir().join(format!("as65c816-lsp-project-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("inc")).unwrap();
    std::fs::write(
        dir.join("as65c816.toml"),
        "entry='main.s'\ninclude=['inc']\n",
    )
    .unwrap();
    std::fs::write(dir.join("main.s"), "base = $10\n.include \"part.s\"\n").unwrap();
    // On its own, part.s uses a symbol it does not define; in its project it is fine.
    let part = "  lda base\n";
    std::fs::write(dir.join("inc/part.s"), part).unwrap();
    let uri = |name: &str| {
        as65c816::lsp::uri_of_path(&format!("{}/{name}", dir.display()))
            .unwrap()
            .as_str()
            .to_string()
    };

    let (server_side, client_side) = Connection::memory();
    let server = std::thread::spawn(move || as65c816::lsp::serve(&server_side));
    let mut client = Client {
        connection: client_side,
        next_id: 0,
    };
    let id = client.send_request("initialize", json!({ "capabilities": {} }));
    client.result(&id);
    client.notify("initialized", json!({}));

    client.notify(
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": uri("inc/part.s"), "languageId": "as65c816", "version": 1, "text": part } }),
    );
    let (published, list) = client.diagnostics();
    // The entry is assembled: its own (empty) diagnostics, and none for part.s.
    assert!(
        published.ends_with("main.s") || published.ends_with("part.s"),
        "{published}"
    );
    assert!(list.is_empty(), "{list:?}");

    // A real mistake in the included file is shown on the included file.
    let broken = "  lda missing\n";
    client.notify(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": uri("inc/part.s"), "version": 2 }, "contentChanges": [{ "text": broken }] }),
    );
    let mut errors = Vec::new();
    // main.s is published (clean) and part.s (with the error), in either order.
    for _ in 0..2 {
        let (published, list) = client.diagnostics();
        if published.ends_with("part.s") {
            errors = list;
        }
    }
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0]["code"], "E0011");

    let id = client.send_request("shutdown", Value::Null);
    client.result(&id);
    client.notify("exit", Value::Null);
    let _ = server.join();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hover_names_what_a_symbol_and_a_directive_are() {
    use as65c816::lsp::hover;
    use lsp_types::Position;
    let at = |line, character| Position { line, character };
    let shown = |h: Option<lsp_types::Hover>| match h.map(|h| h.contents) {
        Some(lsp_types::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    let text = ".enum Colour
 Red
 Green
.endenum
.struct Point
 x .byte
.endstruct
limit = 3
lab: nop
 jmp Colour
 jmp Point
 jmp limit
 jmp lab
";
    assert!(shown(hover(text, at(9, 7))).contains("enum `Colour`"));
    assert!(shown(hover(text, at(10, 7))).contains("struct `Point`"));
    assert!(shown(hover(text, at(11, 7))).contains("constant `limit`"));
    assert!(shown(hover(text, at(12, 7))).contains("label `lab`"));
    assert!(shown(hover(" .dl 1\n", at(0, 2))).contains("24-bit"));
    assert!(shown(hover(" .long 1\n", at(0, 2))).contains("24-bit"));
    assert!(shown(hover(" .faraddr 1\n", at(0, 2))).contains("24-bit"));
    for word in [".export", ".import", ".global"] {
        assert!(
            shown(hover(&format!(" {word} x\n"), at(0, 2))).contains("one file is one program"),
            "{word}"
        );
    }
}

#[test]
fn a_local_label_belongs_to_the_global_label_before_it() {
    use as65c816::lsp::references;
    use lsp_types::Position;
    let text = "one:\n@x: bra @x\ntwo = 1\n@x: bra @x\nthree:\n@x: bra @x\n";
    let at = |line, character| Position { line, character };
    let lines = |r: Vec<lsp_types::Range>| -> Vec<u32> { r.iter().map(|r| r.start.line).collect() };
    // A constant is not a scope: both `@x` after `one:` and before `three:` are one's.
    assert_eq!(lines(references(text, at(1, 10), true)), [1, 1, 3, 3]);
    assert_eq!(lines(references(text, at(5, 10), true)), [5, 5]);
}

#[test]
fn segments_without_a_layout_are_not_the_users_mistake() {
    use std::collections::HashMap;
    let docs = HashMap::from([(
        "/x/a.s".to_string(),
        ".segment \"CODE\"\n nop\n.segment \"DATA\"\n.db 1\n lda missing\n".to_string(),
    )]);
    let by_file = as65c816::lsp::diagnostics("/x/a.s", &docs);
    let codes: Vec<_> = by_file["/x/a.s"]
        .iter()
        .map(|d| format!("{:?}", d.code))
        .collect();
    // The undefined symbol is reported; the missing layout (E0020, E0022) is not.
    assert!(codes.iter().any(|c| c.contains("E0011")), "{codes:?}");
    assert!(
        !codes
            .iter()
            .any(|c| c.contains("E0020") || c.contains("E0022")),
        "{codes:?}"
    );
}

#[test]
fn a_segment_without_a_layout_alone_says_nothing() {
    use std::collections::HashMap;
    let docs = HashMap::from([(
        "/x/a.s".to_string(),
        ".segment \"CODE\"\n nop\n".to_string(),
    )]);
    let by_file = as65c816::lsp::diagnostics("/x/a.s", &docs);
    assert!(by_file["/x/a.s"].is_empty(), "{:?}", by_file["/x/a.s"]);
}

#[test]
fn rename_to_a_name_that_differs_only_in_case_is_a_new_name_for_a_label_not_a_macro() {
    use as65c816::lsp::rename;
    use lsp_types::Position;
    let at = |line, character| Position { line, character };
    // Labels are case sensitive: `Taken` is in use, `taken` is not.
    let text = "alpha: nop\nTaken: nop\n jmp alpha\n";
    assert!(
        rename(text, at(0, 2), "Taken")
            .unwrap_err()
            .contains("already defined")
    );
    assert_eq!(rename(text, at(0, 2), "taken").unwrap().len(), 2);
    // Macros are not: `.macro Mac` and a rename to `MAC` clash with it, in any case.
    let text = ".macro Mac\n nop\n.endm\n.macro Other\n nop\n.endm\n mac\n";
    assert!(
        rename(text, at(3, 8), "MAC")
            .unwrap_err()
            .contains("already defined")
    );
}
