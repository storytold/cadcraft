#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Multi-root headless MCP client demo for CADCraft.

Launches ``cadcraft-cli mcp --headless`` confined to two read roots and one
write root, then walks through a complete JSON-RPC 2.0 stdio session:

1. ``initialize`` handshake + ``notifications/initialized``
2. ``tools/list`` discovery
3. ``agent_folders`` inspection (verifying multi-root confinement)
4. ``open`` a DXF from allowed read root #1
5. Out-of-root denial check (``open`` outside all roots returns ``isError``)
6. Running AutoLISP from allowed read root #2 via ``command_line``
7. Saving a DXF copy and plotting a PDF into the allowed write root

Requires Python 3.10+ (standard library only) and ``cadcraft-cli`` on PATH
(or passed via ``--cadcraft-cli``).

Example usage::

    python examples/mcp/multi_root_headless_demo.py \\
        --read-root-1 ./examples \\
        --read-root-2 ./examples/autolisp \\
        --write-root ./work/out \\
        --dxf ./examples/apartment.dxf \\
        --lisp-file ./examples/autolisp/aia_layer_audit.lsp
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import subprocess
import sys
from typing import Any

PROTOCOL_VERSION = "2025-06-18"
CLIENT_NAME = "cadcraft-multi-root-demo"
CLIENT_VERSION = "1.0.0"


class McpProtocolError(RuntimeError):
    """Raised when the MCP server returns a JSON-RPC error or closes early."""


class McpStdioClient:
    """Minimal newline-delimited JSON-RPC 2.0 client over stdio."""

    def __init__(self, command: list[str]) -> None:
        self._command = command
        self._proc: subprocess.Popen[str] | None = None
        self._next_id = 1

    def __enter__(self) -> McpStdioClient:
        self._proc = subprocess.Popen(
            self._command,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            bufsize=1,
        )
        return self

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        if self._proc is None:
            return
        try:
            if self._proc.stdin is not None and not self._proc.stdin.closed:
                self._proc.stdin.close()
            self._proc.wait(timeout=5.0)
        except subprocess.TimeoutExpired:
            self._proc.terminate()
            try:
                self._proc.wait(timeout=3.0)
            except subprocess.TimeoutExpired:
                self._proc.kill()
                self._proc.wait(timeout=3.0)
        finally:
            if self._proc.stdout is not None and not self._proc.stdout.closed:
                self._proc.stdout.close()
            if self._proc.stderr is not None and not self._proc.stderr.closed:
                self._proc.stderr.close()

    def _send_line(self, message: dict[str, Any]) -> None:
        if self._proc is None or self._proc.stdin is None:
            raise McpProtocolError("MCP process is not running")
        payload = json.dumps(message, separators=(",", ":"))
        self._proc.stdin.write(payload + "\n")
        self._proc.stdin.flush()

    def _read_stderr(self) -> str:
        if self._proc is None or self._proc.stderr is None:
            return ""
        if self._proc.poll() is None:
            return ""
        return self._proc.stderr.read().strip()

    def request(self, method: str, params: dict[str, Any] | None = None) -> dict[str, Any]:
        """Send a JSON-RPC request and return its ``result`` object."""
        req_id = self._next_id
        self._next_id += 1
        envelope: dict[str, Any] = {
            "jsonrpc": "2.0",
            "id": req_id,
            "method": method,
            "params": params if params is not None else {},
        }
        self._send_line(envelope)
        if self._proc is None or self._proc.stdout is None:
            raise McpProtocolError("MCP process stdout is unavailable")
        raw_line = self._proc.stdout.readline()
        if not raw_line:
            stderr_text = self._read_stderr()
            detail = f": {stderr_text}" if stderr_text else ""
            raise McpProtocolError(f"MCP server closed stdout on {method}{detail}")
        try:
            reply = json.loads(raw_line)
        except json.JSONDecodeError as exc:
            raise McpProtocolError(f"Invalid JSON reply for {method}: {raw_line!r}") from exc
        if "error" in reply:
            err = reply["error"]
            raise McpProtocolError(f"JSON-RPC error {err.get('code')} on {method}: {err.get('message')}")
        result = reply.get("result")
        if not isinstance(result, dict):
            raise McpProtocolError(f"Unexpected result payload for {method}: {reply!r}")
        return result

    def notify(self, method: str, params: dict[str, Any] | None = None) -> None:
        """Send a JSON-RPC notification (no response expected)."""
        envelope: dict[str, Any] = {
            "jsonrpc": "2.0",
            "method": method,
        }
        if params is not None:
            envelope["params"] = params
        self._send_line(envelope)

    def call_tool(self, name: str, arguments: dict[str, Any]) -> tuple[bool, Any]:
        """Invoke an MCP tool and return ``(is_error, decoded_content)``."""
        result = self.request("tools/call", {"name": name, "arguments": arguments})
        is_error = bool(result.get("isError", False))
        content = result.get("content", [])
        if not isinstance(content, list) or not content:
            return is_error, result
        first = content[0]
        if isinstance(first, dict) and first.get("type") == "text":
            text_value = str(first.get("text", ""))
            try:
                return is_error, json.loads(text_value)
            except json.JSONDecodeError:
                return is_error, text_value
        return is_error, first


def build_server_command(
    cli_bin: str,
    read_root_1: Path,
    read_root_2: Path,
    write_root: Path,
) -> list[str]:
    """Build the ``cadcraft-cli mcp --headless`` command with multi-root flags."""
    return [
        cli_bin,
        "mcp",
        "--headless",
        "--automation-read-root",
        str(read_root_1),
        "--automation-read-root",
        str(read_root_2),
        "--automation-write-root",
        str(write_root),
    ]


def escape_lisp_path(path: Path) -> str:
    """Format a path with forward slashes and escaped quotes for AutoLISP."""
    posix = path.resolve().as_posix()
    return posix.replace("\\", "/").replace('"', '\\"')


def ensure_existing_dir(path: Path, label: str) -> Path:
    """Resolve PATH and verify it is an existing directory."""
    resolved = path.resolve()
    if not resolved.is_dir():
        raise FileNotFoundError(
            f"{label} does not exist or is not a directory: {resolved}. "
            "CADCraft requires every --automation-*-root folder to exist before launch."
        )
    return resolved


def run_demo(args: argparse.Namespace) -> int:
    """Execute the multi-root headless MCP walkthrough."""
    read_root_1 = ensure_existing_dir(Path(args.read_root_1), "read root #1")
    read_root_2 = ensure_existing_dir(Path(args.read_root_2), "read root #2")
    write_root = ensure_existing_dir(Path(args.write_root), "write root")

    input_dxf = Path(args.dxf).resolve()
    if not input_dxf.is_file():
        raise FileNotFoundError(f"Input DXF not found: {input_dxf}")

    outside_dxf = Path(args.outside_path).resolve()
    lisp_file = Path(args.lisp_file).resolve() if args.lisp_file else None
    if lisp_file is not None and not lisp_file.is_file():
        raise FileNotFoundError(f"AutoLISP file not found: {lisp_file}")

    server_cmd = build_server_command(args.cadcraft_cli, read_root_1, read_root_2, write_root)
    print("Launching:", " ".join(server_cmd))

    with McpStdioClient(server_cmd) as client:
        # 1. MCP lifecycle handshake.
        init_res = client.request(
            "initialize",
            {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {"name": CLIENT_NAME, "version": CLIENT_VERSION},
            },
        )
        server_info = init_res.get("serverInfo", {})
        print(
            f"[1/7] Connected to {server_info.get('name', 'cadcraft')} "
            f"v{server_info.get('version', 'unknown')} "
            f"(protocol {init_res.get('protocolVersion', PROTOCOL_VERSION)})"
        )
        client.notify("notifications/initialized")

        # 2. Discover tools.
        tools_res = client.request("tools/list", {})
        tool_names = [t.get("name", "") for t in tools_res.get("tools", []) if isinstance(t, dict)]
        print(f"[2/7] tools/list returned {len(tool_names)} tools: {', '.join(tool_names)}")

        # 3. Inspect multi-root folder confinement.
        err, folders = client.call_tool("agent_folders", {})
        if err:
            raise McpProtocolError(f"agent_folders failed: {folders}")
        print("[3/7] agent_folders:", json.dumps(folders, indent=2))
        if not isinstance(folders, dict) or not folders.get("confined"):
            raise McpProtocolError("Expected confined=true when automation roots are passed")

        # 4. Open a DXF from allowed read root #1.
        err, opened = client.call_tool("open", {"path": str(input_dxf)})
        if err:
            raise McpProtocolError(f"Failed to open allowed DXF {input_dxf}: {opened}")
        print(f"[4/7] Opened allowed DXF: {input_dxf}")

        # 5. Confirm out-of-root denial returns isError=True.
        denied_err, denied_msg = client.call_tool("open", {"path": str(outside_dxf)})
        if not denied_err:
            raise McpProtocolError(
                f"Expected confinement refusal for out-of-root path {outside_dxf}, got: {denied_msg}"
            )
        print(f"[5/7] Out-of-root open properly refused (isError=True): {denied_msg}")

        # 6. Run AutoLISP via command_line (load from read root #2 if provided, then run command).
        if lisp_file is not None:
            load_expr = f'(load "{escape_lisp_path(lisp_file)}")'
            err, load_res = client.call_tool("command_line", {"text": load_expr})
            if err or (isinstance(load_res, dict) and load_res.get("error")):
                raise McpProtocolError(f"AutoLISP load failed: {load_res}")
            err, audit_res = client.call_tool("command_line", {"text": args.lisp_command})
            if err or (isinstance(audit_res, dict) and audit_res.get("error")):
                raise McpProtocolError(f"AutoLISP command {args.lisp_command} failed: {audit_res}")
            output_lines = audit_res.get("output", []) if isinstance(audit_res, dict) else [str(audit_res)]
            print(f"[6/7] AutoLISP {args.lisp_command} output ({len(output_lines)} lines):")
            for line in output_lines:
                print(f"      {line}")
        else:
            inline_expr = '(princ (strcat "Entities loaded, CLAYER=" (getvar "CLAYER")))'
            err, inline_res = client.call_tool("command_line", {"text": inline_expr})
            if err or (isinstance(inline_res, dict) and inline_res.get("error")):
                raise McpProtocolError(f"Inline AutoLISP failed: {inline_res}")
            print("[6/7] Inline AutoLISP output:", json.dumps(inline_res))

        # 7. Save DXF copy and plot PDF inside the allowed write root.
        out_dxf = write_root / "audited_copy.dxf"
        out_pdf = write_root / "audited_sheet.pdf"

        err, saved = client.call_tool("save", {"path": str(out_dxf)})
        if err:
            raise McpProtocolError(f"Failed to save DXF to write root: {saved}")

        err, plotted = client.call_tool(
            "execute",
            {
                "command": "plot",
                "params": {
                    "path": str(out_pdf),
                    "layout": "Model",
                    "device": "CADCraft PDF",
                    "paper": "ISO A3",
                    "landscape": True,
                    "plotArea": "extents",
                    "fit": True,
                    "center": True,
                    "plotStyleTable": "monochrome.ctb",
                    "lineweights": True,
                },
            },
        )
        if err:
            raise McpProtocolError(f"Failed to plot PDF to write root: {plotted}")

        print(f"[7/7] Saved DXF -> {out_dxf}")
        print(f"      Plotted PDF -> {out_pdf} ({json.dumps(plotted)})")

    return 0


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    """Parse CLI arguments."""
    parser = argparse.ArgumentParser(
        description="Demonstrate CADCraft headless MCP with multi-root confinement."
    )
    parser.add_argument(
        "--cadcraft-cli",
        default="cadcraft-cli",
        help="Path or executable name for cadcraft-cli (default: cadcraft-cli).",
    )
    parser.add_argument(
        "--read-root-1",
        default="./work/in/drawings",
        help="First allowed read root containing input DXF files (default: ./work/in/drawings).",
    )
    parser.add_argument(
        "--read-root-2",
        default="./work/in/scripts",
        help="Second allowed read root containing AutoLISP files (default: ./work/in/scripts).",
    )
    parser.add_argument(
        "--write-root",
        default="./work/out",
        help="Allowed write root for saved DXF and plotted PDF outputs (default: ./work/out).",
    )
    parser.add_argument(
        "--dxf",
        default="./work/in/drawings/sample.dxf",
        help="Input DXF file located inside --read-root-1 (default: ./work/in/drawings/sample.dxf).",
    )
    parser.add_argument(
        "--outside-path",
        default="./outside/forbidden.dxf",
        help="Path outside all roots used to demonstrate confinement refusal (default: ./outside/forbidden.dxf).",
    )
    parser.add_argument(
        "--lisp-file",
        default="",
        help="Optional AutoLISP file inside --read-root-2 to load via command_line.",
    )
    parser.add_argument(
        "--lisp-command",
        default="AIA_AUDIT",
        help="Command to invoke after loading --lisp-file (default: AIA_AUDIT).",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    """CLI entry point."""
    args = parse_args(argv)
    try:
        return run_demo(args)
    except (FileNotFoundError, McpProtocolError, OSError) as exc:
        print(f"Error: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
