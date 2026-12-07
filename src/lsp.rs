//! A language server: diagnostics, formatting, outline, go to definition and completion.
//!
//! The analysis is in plain functions over text (so it is testable and reusable by other
//! editors); [`serve`] is the protocol loop around them.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::str::FromStr;

use lsp_server::{Connection, Message, Notification, Request, RequestId, Response};
use lsp_types::notification::{
    DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument, Notification as _,
    PublishDiagnostics,
};
use lsp_types::request::{
    Completion, DocumentSymbolRequest, Formatting, GotoDefinition, Request as _,
};
use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionOptions, CompletionParams, CompletionResponse,
    Diagnostic, DiagnosticSeverity, DidChangeTextDocumentParams, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, DocumentFormattingParams, DocumentSymbol, DocumentSymbolParams,
    DocumentSymbolResponse, GotoDefinitionParams, GotoDefinitionResponse, Location, NumberOrString,
    OneOf, Position, PublishDiagnosticsParams, Range, ServerCapabilities, SymbolKind,
    TextDocumentSyncCapability, TextDocumentSyncKind, TextEdit, Uri,
};
use m65c816_isa::opcodes::Mnemonic;
use rowan::{NodeOrToken, TextSize};

use crate::diag::{Diagnostics, Severity};
use crate::format::format_source;
use crate::parser::parse;
use crate::source::{FsLoader, LoadError, Loaded, SourceLoader, candidates};
use crate::syntax::SyntaxKind;
use crate::{Options, assemble};

type BoxError = Box<dyn Error + Send + Sync>;

// ---------------------------------------------------------------------------------------------
// Positions and URIs.

/// The LSP position (line, UTF-16 column) of a byte offset.
pub fn position_of(text: &str, offset: usize) -> Position {
    let offset = offset.min(text.len());
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    let column = before[start..].encode_utf16().count();
    Position::new(line as u32, column as u32)
}

/// The byte offset of an LSP position (clamped to the line and the text).
pub fn offset_of(text: &str, position: Position) -> usize {
    let mut start = 0;
    for _ in 0..position.line {
        match text[start..].find('\n') {
            Some(i) => start += i + 1,
            None => return text.len(),
        }
    }
    let line_end = text[start..].find('\n').map_or(text.len(), |i| start + i);
    let mut units = 0;
    for (i, c) in text[start..line_end].char_indices() {
        if units >= position.character {
            return start + i;
        }
        units += c.len_utf16() as u32;
    }
    line_end
}

fn range_of(text: &str, start: usize, end: usize) -> Range {
    Range::new(position_of(text, start), position_of(text, end))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = text
            .get(i + 1..i + 3)
            .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()));
        match (bytes[i], hex) {
            (b'%', Some(hex)) => {
                out.push(u8::from_str_radix(hex, 16).expect("two hex digits"));
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode(path: &str) -> String {
    let mut out = String::new();
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~:".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The file path of a `file:` URI.
pub fn path_of_uri(uri: &Uri) -> Option<String> {
    let rest = uri.as_str().strip_prefix("file://")?;
    Some(percent_decode(rest))
}

/// The `file:` URI of an absolute path.
pub fn uri_of_path(path: &str) -> Option<Uri> {
    Uri::from_str(&format!("file://{}", percent_encode(path))).ok()
}

// ---------------------------------------------------------------------------------------------
// Diagnostics.

/// Open documents win over the disk.
struct Overlay<'a> {
    docs: &'a HashMap<String, String>,
    fs: FsLoader,
}

impl SourceLoader for Overlay<'_> {
    fn load(&self, request: &str, including: Option<&str>) -> Result<Loaded, LoadError> {
        for name in candidates(request, including, &self.fs.include_dirs) {
            if let Some(text) = self.docs.get(&name) {
                return Ok(Loaded {
                    name,
                    bytes: text.clone().into_bytes(),
                });
            }
        }
        self.fs.load(request, including)
    }
}

/// Assemble `entry` (an open document, keyed by path) and give the diagnostics by file name.
pub fn diagnostics(
    entry: &str,
    docs: &HashMap<String, String>,
) -> HashMap<String, Vec<Diagnostic>> {
    let loader = Overlay {
        docs,
        fs: FsLoader {
            include_dirs: Vec::new(),
        },
    };
    let mut sink = Diagnostics::new();
    let assembly = assemble(entry, &loader, &mut sink, &Options::default());
    let mut by_file: HashMap<String, Vec<Diagnostic>> = HashMap::new();
    by_file.entry(entry.to_string()).or_default();
    for d in sink.iter() {
        // Segments need a layout the editor does not know about: not the user's mistake.
        if d.code == "E0020" || d.code == "E0022" {
            continue;
        }
        let (file, range) = match d
            .span
            .and_then(|s| Some((s, assembly.files.get(s.file.0 as usize)?)))
        {
            Some((span, file)) => {
                // Inside a macro expansion: show it on the line that made the call.
                if let Some((name, line)) = expansion_site(&file.name) {
                    let line = line.saturating_sub(1) as u32;
                    (
                        name,
                        Range::new(Position::new(line, 0), Position::new(line, 1000)),
                    )
                } else {
                    (
                        file.name.clone(),
                        range_of(&file.text, span.start as usize, span.end as usize),
                    )
                }
            }
            None => (entry.to_string(), Range::default()),
        };
        let severity = match d.severity {
            Severity::Error => DiagnosticSeverity::ERROR,
            Severity::Warning => DiagnosticSeverity::WARNING,
            Severity::Note => DiagnosticSeverity::INFORMATION,
        };
        by_file.entry(file).or_default().push(Diagnostic {
            range,
            severity: Some(severity),
            code: Some(NumberOrString::String(d.code.to_string())),
            source: Some("as65c816".into()),
            message: d.message.clone(),
            ..Default::default()
        });
    }
    by_file
}

/// `name (expanded at file:LINE)` gives `(file, LINE)`.
fn expansion_site(name: &str) -> Option<(String, usize)> {
    let rest = name.split_once(" (expanded at ")?.1.strip_suffix(')')?;
    let (file, line) = rest.rsplit_once(':')?;
    Some((file.to_string(), line.parse().ok()?))
}

// ---------------------------------------------------------------------------------------------
// The outline: labels, constants, macros, structs and enums.

struct Def {
    /// What references resolve to: `name`, `scope@local`, `Block::member`, or a macro's name.
    key: String,
    name: String,
    kind: SymbolKind,
    range: Range,
    selection: Range,
}

fn is_local(name: &str) -> bool {
    name.starts_with('@')
}

fn outline(text: &str) -> Vec<Def> {
    let root = parse(text).syntax();
    let mut defs = Vec::new();
    let mut scope = String::new();
    let mut block: Option<String> = None;
    for line in root.children() {
        let line_start: usize = line.text_range().start().into();
        let line_end: usize = line.text_range().end().into();
        let line_range = range_of(
            text,
            line_start,
            text[line_start..line_end].trim_end().len() + line_start,
        );
        for node in line.children() {
            match node.kind() {
                SyntaxKind::Label | SyntaxKind::Assign => {
                    let Some(token) = node
                        .children_with_tokens()
                        .filter_map(NodeOrToken::into_token)
                        .find(|t| t.kind() == SyntaxKind::Ident)
                    else {
                        continue;
                    };
                    let name = token.text().to_string();
                    let key = match (&block, is_local(&name)) {
                        (Some(b), _) => format!("{b}::{name}"),
                        (None, true) => format!("{scope}{name}"),
                        (None, false) => name.clone(),
                    };
                    if node.kind() == SyntaxKind::Label && !is_local(&name) && block.is_none() {
                        scope = name.clone();
                    }
                    let kind = if node.kind() == SyntaxKind::Label {
                        SymbolKind::FUNCTION
                    } else {
                        SymbolKind::CONSTANT
                    };
                    let r = token.text_range();
                    defs.push(Def {
                        key,
                        name,
                        kind,
                        range: line_range,
                        selection: range_of(text, r.start().into(), r.end().into()),
                    });
                }
                SyntaxKind::Directive => {
                    let Some(head) = node.first_token() else {
                        continue;
                    };
                    let directive = head.text().to_ascii_lowercase();
                    match directive.as_str() {
                        ".macro" | ".struct" | ".enum" => {
                            let Some(arg) =
                                node.children().find(|c| c.kind() == SyntaxKind::NameRef)
                            else {
                                continue;
                            };
                            let name = arg.text().to_string().trim().to_string();
                            let (kind, key) = match directive.as_str() {
                                ".macro" => (SymbolKind::FUNCTION, name.to_ascii_lowercase()),
                                ".struct" => (SymbolKind::STRUCT, name.clone()),
                                _ => (SymbolKind::ENUM, name.clone()),
                            };
                            if directive != ".macro" {
                                block = Some(name.clone());
                            }
                            let r = arg.text_range();
                            defs.push(Def {
                                key,
                                name,
                                kind,
                                range: line_range,
                                selection: range_of(text, r.start().into(), r.end().into()),
                            });
                        }
                        ".endstruct" | ".endenum" => block = None,
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
    defs
}

/// The outline as LSP document symbols.
pub fn symbols(text: &str) -> Vec<DocumentSymbol> {
    outline(text)
        .into_iter()
        .map(|d| {
            #[allow(deprecated)]
            DocumentSymbol {
                name: d.name,
                detail: None,
                kind: d.kind,
                tags: None,
                deprecated: None,
                range: d.range,
                selection_range: d.selection,
                children: None,
            }
        })
        .collect()
}

/// The key a reference at `offset` looks for.
fn reference_key(text: &str, offset: usize) -> Option<String> {
    let root = parse(text).syntax();
    let token = root
        .token_at_offset(TextSize::try_from(offset).ok()?)
        .find(|t| matches!(t.kind(), SyntaxKind::Ident | SyntaxKind::DotIdent))?;
    let name = token.text().trim_start_matches('.').to_string();
    if token.kind() == SyntaxKind::DotIdent || !is_local(&name) {
        // Macros are case-insensitive; everything else is exact.
        return Some(name);
    }
    // `@local`: the scope is the last global label above.
    let upto = &text[..token.text_range().start().into()];
    let scope = outline(upto)
        .into_iter()
        .rev()
        .find(|d| d.kind == SymbolKind::FUNCTION && !is_local(&d.name) && d.key == d.name)
        .map(|d| d.name)
        .unwrap_or_default();
    Some(format!("{scope}{name}"))
}

/// Where the name under `position` is defined, in this document.
pub fn definition(text: &str, position: Position) -> Option<Range> {
    let key = reference_key(text, offset_of(text, position))?;
    let defs = outline(text);
    defs.iter()
        .find(|d| d.key == key)
        .or_else(|| defs.iter().find(|d| d.key == key.to_ascii_lowercase()))
        .map(|d| d.selection)
}

// ---------------------------------------------------------------------------------------------
// Completion and formatting.

const DIRECTIVES: &[&str] = &[
    ".org",
    ".a8",
    ".a16",
    ".i8",
    ".i16",
    ".ds",
    ".space",
    ".db",
    ".byte",
    ".dw",
    ".word",
    ".dl",
    ".long",
    ".faraddr",
    ".export",
    ".include",
    ".incbin",
    ".segment",
    ".if",
    ".ifdef",
    ".ifndef",
    ".elseif",
    ".else",
    ".endif",
    ".macro",
    ".endm",
    ".rept",
    ".endr",
    ".struct",
    ".endstruct",
    ".enum",
    ".endenum",
];

/// Instructions, directives and the labels of this document.
pub fn completions(text: &str) -> Vec<CompletionItem> {
    let item = |label: &str, kind| CompletionItem {
        label: label.to_string(),
        kind: Some(kind),
        ..Default::default()
    };
    let mut items: Vec<CompletionItem> = Mnemonic::ALL
        .iter()
        .map(|m| {
            item(
                &m.as_str().to_ascii_lowercase(),
                CompletionItemKind::KEYWORD,
            )
        })
        .collect();
    items.extend(
        DIRECTIVES
            .iter()
            .map(|d| item(d, CompletionItemKind::KEYWORD)),
    );
    let mut seen = HashSet::new();
    for def in outline(text) {
        if seen.insert(def.name.clone()) {
            let kind = match def.kind {
                SymbolKind::CONSTANT => CompletionItemKind::CONSTANT,
                _ => CompletionItemKind::FUNCTION,
            };
            items.push(item(&def.name, kind));
        }
    }
    items
}

/// The edit that formats the whole document, or none if it already is.
pub fn format_edits(text: &str) -> Vec<TextEdit> {
    let formatted = format_source(text);
    if formatted == text {
        return Vec::new();
    }
    vec![TextEdit {
        range: range_of(text, 0, text.len()),
        new_text: formatted,
    }]
}

// ---------------------------------------------------------------------------------------------
// The server.

struct Server<'a> {
    connection: &'a Connection,
    docs: HashMap<String, String>,
    /// For each document we published for: the files we published diagnostics on.
    published: HashMap<String, HashSet<String>>,
}

/// Run until the client shuts down. `connection` is stdio in the program, in memory in tests.
pub fn serve(connection: &Connection) -> Result<(), BoxError> {
    let capabilities = ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
        document_formatting_provider: Some(OneOf::Left(true)),
        document_symbol_provider: Some(OneOf::Left(true)),
        definition_provider: Some(OneOf::Left(true)),
        completion_provider: Some(CompletionOptions::default()),
        ..Default::default()
    };
    connection.initialize(serde_json::to_value(capabilities)?)?;
    let mut server = Server {
        connection,
        docs: HashMap::new(),
        published: HashMap::new(),
    };
    for message in &connection.receiver {
        match message {
            Message::Request(request) => {
                if connection.handle_shutdown(&request)? {
                    return Ok(());
                }
                server.request(request)?;
            }
            Message::Notification(notification) => server.notification(notification)?,
            Message::Response(_) => {}
        }
    }
    Ok(())
}

impl Server<'_> {
    fn reply<R: serde::Serialize>(&self, id: RequestId, result: R) -> Result<(), BoxError> {
        self.connection
            .sender
            .send(Message::Response(Response::new_ok(id, result)))?;
        Ok(())
    }

    /// The request's parameters, or (after telling the client they are wrong) `None`.
    fn params<P: serde::de::DeserializeOwned>(
        &self,
        id: &RequestId,
        params: serde_json::Value,
    ) -> Result<Option<P>, BoxError> {
        match serde_json::from_value(params) {
            Ok(p) => Ok(Some(p)),
            Err(e) => {
                let error =
                    Response::new_err(id.clone(), -32602, format!("invalid parameters: {e}"));
                self.connection.sender.send(Message::Response(error))?;
                Ok(None)
            }
        }
    }

    fn text_of(&self, uri: &Uri) -> Option<&String> {
        self.docs.get(&path_of_uri(uri)?)
    }

    fn request(&mut self, request: Request) -> Result<(), BoxError> {
        let Request { id, method, params } = request;
        match method.as_str() {
            Formatting::METHOD => {
                let Some(p) = self.params::<DocumentFormattingParams>(&id, params)? else {
                    return Ok(());
                };
                let edits = self.text_of(&p.text_document.uri).map(|t| format_edits(t));
                self.reply(id, edits)
            }
            DocumentSymbolRequest::METHOD => {
                let Some(p) = self.params::<DocumentSymbolParams>(&id, params)? else {
                    return Ok(());
                };
                let symbols = self
                    .text_of(&p.text_document.uri)
                    .map(|t| DocumentSymbolResponse::Nested(symbols(t)));
                self.reply(id, symbols)
            }
            GotoDefinition::METHOD => {
                let Some(p) = self.params::<GotoDefinitionParams>(&id, params)? else {
                    return Ok(());
                };
                let at = p.text_document_position_params;
                let found = self
                    .text_of(&at.text_document.uri)
                    .and_then(|t| definition(t, at.position));
                let response = found.map(|range| {
                    GotoDefinitionResponse::Scalar(Location {
                        uri: at.text_document.uri.clone(),
                        range,
                    })
                });
                self.reply(id, response)
            }
            Completion::METHOD => {
                let Some(p) = self.params::<CompletionParams>(&id, params)? else {
                    return Ok(());
                };
                let items = self
                    .text_of(&p.text_document_position.text_document.uri)
                    .map(|t| CompletionResponse::Array(completions(t)));
                self.reply(id, items)
            }
            other => {
                let error = Response::new_err(id, -32601, format!("method not found: {other}"));
                self.connection.sender.send(Message::Response(error))?;
                Ok(())
            }
        }
    }

    fn notification(&mut self, notification: Notification) -> Result<(), BoxError> {
        match notification.method.as_str() {
            DidOpenTextDocument::METHOD => {
                let Ok(p) =
                    serde_json::from_value::<DidOpenTextDocumentParams>(notification.params)
                else {
                    return Ok(());
                };
                if let Some(path) = path_of_uri(&p.text_document.uri) {
                    self.docs.insert(path.clone(), p.text_document.text);
                    self.analyse(&path)?;
                }
            }
            DidChangeTextDocument::METHOD => {
                let Ok(p) =
                    serde_json::from_value::<DidChangeTextDocumentParams>(notification.params)
                else {
                    return Ok(());
                };
                // Full sync: the last change is the whole text.
                if let (Some(path), Some(change)) = (
                    path_of_uri(&p.text_document.uri),
                    p.content_changes.into_iter().last(),
                ) {
                    self.docs.insert(path.clone(), change.text);
                    self.analyse(&path)?;
                }
            }
            DidCloseTextDocument::METHOD => {
                let Ok(p) =
                    serde_json::from_value::<DidCloseTextDocumentParams>(notification.params)
                else {
                    return Ok(());
                };
                if let Some(path) = path_of_uri(&p.text_document.uri) {
                    self.docs.remove(&path);
                    self.clear(&path)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn publish(&self, file: &str, diagnostics: Vec<Diagnostic>) -> Result<(), BoxError> {
        let Some(uri) = uri_of_path(file) else {
            return Ok(());
        };
        let params = PublishDiagnosticsParams {
            uri,
            diagnostics,
            version: None,
        };
        self.connection
            .sender
            .send(Message::Notification(Notification::new(
                PublishDiagnostics::METHOD.to_string(),
                params,
            )))?;
        Ok(())
    }

    fn analyse(&mut self, entry: &str) -> Result<(), BoxError> {
        let by_file = diagnostics(entry, &self.docs);
        let before = self.published.remove(entry).unwrap_or_default();
        for stale in before.iter().filter(|f| !by_file.contains_key(*f)) {
            self.publish(stale, Vec::new())?;
        }
        let mut now = HashSet::new();
        for (file, list) in by_file {
            self.publish(&file, list)?;
            now.insert(file);
        }
        self.published.insert(entry.to_string(), now);
        Ok(())
    }

    fn clear(&mut self, entry: &str) -> Result<(), BoxError> {
        for file in self.published.remove(entry).unwrap_or_default() {
            self.publish(&file, Vec::new())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_count_utf16_units() {
        let text = "ab\nc\u{e9}\u{1F600}x\n";
        assert_eq!(position_of(text, 0), Position::new(0, 0));
        assert_eq!(position_of(text, 3), Position::new(1, 0));
        // after "c", "é" (1 unit) and the emoji (2 units)
        let x = text.find('x').unwrap();
        assert_eq!(position_of(text, x), Position::new(1, 4));
        assert_eq!(offset_of(text, Position::new(1, 4)), x);
        assert_eq!(
            offset_of(text, Position::new(1, 2)),
            text.find('\u{1F600}').unwrap()
        );
        // Past the end of a line or the text: clamped.
        assert_eq!(offset_of(text, Position::new(0, 99)), 2);
        assert_eq!(offset_of(text, Position::new(99, 0)), text.len());
        assert_eq!(position_of(text, 9999), position_of(text, text.len()));
    }

    #[test]
    fn uris_and_paths() {
        let uri = uri_of_path("/tmp/my dir/a.s").unwrap();
        assert_eq!(uri.as_str(), "file:///tmp/my%20dir/a.s");
        assert_eq!(path_of_uri(&uri).unwrap(), "/tmp/my dir/a.s");
        assert_eq!(path_of_uri(&Uri::from_str("http://x/y").unwrap()), None);
        assert_eq!(percent_decode("100%"), "100%"); // a lone % is kept
        assert_eq!(percent_decode("a%zzb"), "a%zzb");
        assert_eq!(percent_decode("a%+fb"), "a%+fb"); // a sign is not a hex digit
        assert_eq!(percent_decode("%C3%A9"), "\u{e9}");
    }

    const PROGRAM: &str = ".macro mac a\n lda #a\n.endm\n.struct S\nx: .word\n.endstruct\nstart: lda #1\n@loop: bra @loop\nother: nop\n@loop: bra @loop\n mac 2\n lda S::x\n jmp start\n";

    fn at(text: &str, needle: &str, nth: usize) -> Position {
        let (i, _) = text.match_indices(needle).nth(nth).unwrap();
        position_of(text, i)
    }

    #[test]
    fn the_outline() {
        let names: Vec<(String, SymbolKind)> = symbols(PROGRAM)
            .into_iter()
            .map(|s| (s.name, s.kind))
            .collect();
        assert_eq!(
            names,
            [
                ("mac".to_string(), SymbolKind::FUNCTION),
                ("S".to_string(), SymbolKind::STRUCT),
                ("x".to_string(), SymbolKind::FUNCTION),
                ("start".to_string(), SymbolKind::FUNCTION),
                ("@loop".to_string(), SymbolKind::FUNCTION),
                ("other".to_string(), SymbolKind::FUNCTION),
                ("@loop".to_string(), SymbolKind::FUNCTION),
            ]
        );
        let first = &symbols(PROGRAM)[3];
        assert_eq!(first.selection_range.start.line, 6);
        let e = symbols("a = 5\n.enum E\nz\n.endenum\n");
        assert_eq!(e[0].kind, SymbolKind::CONSTANT);
        assert_eq!(e[1].kind, SymbolKind::ENUM);
    }

    #[test]
    fn incomplete_directives_have_no_outline_entry() {
        assert!(symbols(".macro\n.struct\n.enum\n.endstruct\n").is_empty());
    }

    #[test]
    fn go_to_definition() {
        let line = |range: Range| range.start.line;
        // A label from a jump.
        assert_eq!(
            line(definition(PROGRAM, at(PROGRAM, "start", 1)).unwrap()),
            6
        );
        // `@loop` means the one in its own scope: the second `bra @loop` goes to the second label.
        assert_eq!(
            line(definition(PROGRAM, at(PROGRAM, "@loop", 1)).unwrap()),
            7
        );
        assert_eq!(
            line(definition(PROGRAM, at(PROGRAM, "@loop", 3)).unwrap()),
            9
        );
        // A macro, called as an instruction; a struct member.
        assert_eq!(
            line(definition(PROGRAM, at(PROGRAM, "mac 2", 0)).unwrap()),
            0
        );
        assert_eq!(
            line(definition(PROGRAM, at(PROGRAM, "S::x", 0)).unwrap()),
            4
        );
        // Nothing there, and not a name.
        assert_eq!(definition(PROGRAM, Position::new(0, 0)), None);
        assert_eq!(definition("lda #1\n", Position::new(0, 6)), None);
        assert_eq!(definition("   \n", Position::new(0, 1)), None);
        // A macro called with the dot form.
        let source = ".macro m\n nop\n.endm\n .m\n";
        assert_eq!(line(definition(source, at(source, ".m\n", 0)).unwrap()), 0);
    }

    #[test]
    fn completion_offers_instructions_directives_and_labels() {
        let items = completions(PROGRAM);
        let has = |label: &str| items.iter().any(|i| i.label == label);
        assert!(has("lda") && has("xce") && has(".org") && has(".struct"));
        assert!(has("start") && has("other") && has("mac"));
        assert_eq!(items.iter().filter(|i| i.label == "@loop").count(), 1);
    }

    #[test]
    fn formatting_is_one_whole_document_edit() {
        assert!(format_edits("    nop\n").is_empty());
        let edits = format_edits(" LDA #1\n");
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].new_text, "    lda #1\n");
        assert_eq!(
            edits[0].range,
            Range::new(Position::new(0, 0), Position::new(1, 0))
        );
    }

    #[test]
    fn diagnostics_come_with_ranges_and_codes() {
        let mut docs = HashMap::new();
        docs.insert(
            "/p/a.s".to_string(),
            " nop\n lda nowhere\n rep #$20\nl: nop\n sep #$20\n bra l\n".to_string(),
        );
        let by_file = diagnostics("/p/a.s", &docs);
        let list = &by_file["/p/a.s"];
        assert_eq!(list.len(), 2, "{list:?}"); // the error, and the width warning after it
        assert_eq!(list[0].severity, Some(DiagnosticSeverity::ERROR));
        assert_eq!(list[0].code, Some(NumberOrString::String("E0011".into())));
        assert_eq!(list[0].range.start, Position::new(1, 1));
        assert_eq!(list[0].source.as_deref(), Some("as65c816"));
        // A warning.
        docs.insert(
            "/p/a.s".to_string(),
            " rep #$20\nl: nop\n sep #$20\n bra l\n".to_string(),
        );
        let list = &diagnostics("/p/a.s", &docs)["/p/a.s"];
        assert_eq!(list[0].severity, Some(DiagnosticSeverity::WARNING));
        // Clean: an entry with no diagnostics (so it can be cleared).
        docs.insert("/p/a.s".to_string(), " nop\n".to_string());
        assert!(diagnostics("/p/a.s", &docs)["/p/a.s"].is_empty());
    }

    #[test]
    fn errors_go_to_the_file_they_are_in_and_expansions_to_the_call() {
        let mut docs = HashMap::new();
        docs.insert(
            "/p/main.s".to_string(),
            " .include \"inc.s\"\n nop\n".to_string(),
        );
        docs.insert("/p/inc.s".to_string(), " lda nowhere\n".to_string());
        let by_file = diagnostics("/p/main.s", &docs);
        assert!(by_file["/p/main.s"].is_empty());
        assert_eq!(by_file["/p/inc.s"].len(), 1);
        // The layout errors an editor cannot know about are dropped.
        docs.insert("/p/main.s".to_string(), ".segment CODE\n nop\n".to_string());
        assert!(diagnostics("/p/main.s", &docs)["/p/main.s"].is_empty());
        // A missing include is an error without a location in an included file.
        docs.insert(
            "/p/main.s".to_string(),
            " .include \"nope.s\"\n".to_string(),
        );
        assert_eq!(diagnostics("/p/main.s", &docs)["/p/main.s"].len(), 1);
        // A macro body error is shown on the line of the call.
        docs.insert(
            "/p/main.s".to_string(),
            ".macro m\n lda nowhere\n.endm\n nop\n m\n".to_string(),
        );
        let list = &diagnostics("/p/main.s", &docs)["/p/main.s"];
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].range.start.line, 4);
        assert_eq!(
            expansion_site("m (expanded at /p/main.s:5)"),
            Some(("/p/main.s".to_string(), 5))
        );
        assert_eq!(expansion_site("/p/main.s"), None);
    }
}
