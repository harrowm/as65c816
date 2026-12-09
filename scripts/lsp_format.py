#!/usr/bin/env python3
"""Ask the language server to format a file, and print what it would write.

    cargo build && python3 scripts/lsp_format.py examples/3dcube/3dcube-as65c816.s

It starts `target/debug/as65c816 lsp`, opens the file, sends `textDocument/formatting`, and prints
the new text of the edit (nothing if the file is already formatted). `--diff` shows the change.
"""
import difflib, json, pathlib, subprocess, sys

def send(proc, message):
    body = json.dumps(message).encode()
    proc.stdin.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
    proc.stdin.flush()

def receive(proc):
    length = 0
    while True:
        line = proc.stdout.readline()
        if not line:
            sys.exit("the server closed")
        if line.lower().startswith(b"content-length:"):
            length = int(line.split(b":")[1])
        if line in (b"\r\n", b"\n"):
            break
    return json.loads(proc.stdout.read(length))

def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    if len(args) != 1:
        sys.exit(__doc__)
    path = pathlib.Path(args[0]).resolve()
    text = path.read_text()
    binary = pathlib.Path(__file__).resolve().parent.parent / "target/debug/as65c816"
    proc = subprocess.Popen([binary, "lsp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    uri = path.as_uri()
    send(proc, {"jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"processId": None, "rootUri": None, "capabilities": {}}})
    receive(proc)
    send(proc, {"jsonrpc": "2.0", "method": "initialized", "params": {}})
    send(proc, {"jsonrpc": "2.0", "method": "textDocument/didOpen",
                "params": {"textDocument": {"uri": uri, "languageId": "asm", "version": 1, "text": text}}})
    send(proc, {"jsonrpc": "2.0", "id": 2, "method": "textDocument/formatting",
                "params": {"textDocument": {"uri": uri}, "options": {"tabSize": 4, "insertSpaces": True}}})
    while True:
        reply = receive(proc)
        if reply.get("id") == 2:
            break
    send(proc, {"jsonrpc": "2.0", "id": 3, "method": "shutdown"})
    proc.kill()
    edits = reply.get("result") or []
    if not edits:
        print("(already formatted)", file=sys.stderr)
        return
    new = edits[0]["newText"]
    if "--diff" in sys.argv:
        sys.stdout.writelines(difflib.unified_diff(text.splitlines(True), new.splitlines(True), "before", "after"))
    else:
        sys.stdout.write(new)

main()
