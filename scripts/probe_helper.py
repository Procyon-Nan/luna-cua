#!/usr/bin/env python3
"""luna-cua helper 端到端探针。

通过 u32 LE 帧 + JSON-RPC 驱动 helper，验证：
capabilities → list_windows → observe → （可选）动作 → wait_for_stable → shutdown。

用法：
  python3 -I probe_helper.py --list
  python3 -I probe_helper.py --observe <windowId>
  python3 -I probe_helper.py --click <windowId>          # 在窗口中心点一下
  python3 -I probe_helper.py --type <windowId> <text>    # 激活后输入文本
"""

import argparse
import json
import struct
import subprocess
import sys
import os

HELPER = os.environ.get(
    "LUNA_HELPER_BIN",
    "/mnt/c/Users/31899/dev/luna-cua/target/debug/lunacua-helper.exe",
)


class Client:
    def __init__(self):
        self.proc = subprocess.Popen(
            [HELPER],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        self.next_id = 1

    def _read_exact(self, n):
        buf = b""
        while len(buf) < n:
            chunk = self.proc.stdout.read(n - len(buf))
            if not chunk:
                raise RuntimeError(f"helper closed stdout after {len(buf)} of {n} bytes")
            buf += chunk
        return buf

    def call(self, method, params=None):
        rid = self.next_id
        self.next_id += 1
        payload = json.dumps(
            {"jsonrpc": "2.0", "id": rid, "method": method, "params": params or {}},
            ensure_ascii=False,
        ).encode("utf-8")
        self.proc.stdin.write(struct.pack("<I", len(payload)) + payload)
        self.proc.stdin.flush()

        while True:
            (length,) = struct.unpack("<I", self._read_exact(4))
            body = self._read_exact(length)
            message = json.loads(body.decode("utf-8"))
            if message.get("id") == rid:
                return message
            print(f"  [notification] {message.get('method')} {message.get('params')}")

    def close(self):
        try:
            self.call("shutdown")
        except Exception:
            pass
        self.proc.stdin.close()
        try:
            self.proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.proc.kill()
        err = self.proc.stderr.read().decode("utf-8", "replace")
        if err.strip():
            print("--- helper stderr ---")
            print(err.strip())

    def drain_stderr(self):
        # 非阻塞读不到就用线程；这里简单跳过，close() 时统一输出。
        return ""


def show(label, message):
    if "error" in message:
        print(f"{label}: ERROR {message['error']}")
    else:
        print(f"{label}: ok")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--observe")
    ap.add_argument("--click")
    ap.add_argument("--type", nargs=2, metavar=("WINDOW", "TEXT"))
    ap.add_argument("--screenshot", action="store_true")
    args = ap.parse_args()

    client = Client()
    try:
        caps = client.call("capabilities")
        show("capabilities", caps)
        print(json.dumps(caps.get("result"), indent=2, ensure_ascii=False))

        if args.list:
            windows = client.call("list_windows")
            show("list_windows", windows)
            for w in windows["result"]["windows"]:
                print(
                    f"  {w['windowId']}  {w['app']:<22} {w['bounds']}  {w['title'][:60]}"
                )
            return

        if args.observe:
            result = client.call(
                "observe",
                {"windowId": args.observe, "includeTree": True,
                 "includeScreenshot": args.screenshot},
            )
            show("observe", result)
            if "error" in result:
                return
            r = result["result"]
            print(f"  observationId = {r['observationId']}  epoch = {r['epoch']}")
            print(f"  elements = {len(r['elements'])}  truncated = {r['truncated']}"
                  f"  elapsedMs = {r['elapsedMs']}")
            if "degraded" in r:
                print(f"  degraded: {r['degraded']}")
            if "screenshots" in r:
                shot = r["screenshots"][0]
                print(f"  screenshot: {shot['bytes']} bytes ({shot['mediaType']})")
            print("--- tree ---")
            print(r["tree"])
            return

        if args.click:
            observed = client.call("observe", {"windowId": args.click})
            show("observe", observed)
            if "error" in observed:
                return
            r = observed["result"]
            bounds = r["window"]["bounds"]
            point = {"x": bounds["width"] // 2, "y": bounds["height"] // 2}
            print(f"  observing id = {r['observationId']}, clicking at {point}")
            receipt = client.call(
                "click",
                {"observationId": r["observationId"], "point": point},
            )
            show("click", receipt)
            print(json.dumps(receipt.get("result"), indent=2))

            wait = client.call(
                "wait_for_stable",
                {"windowId": args.click, "timeoutMs": 3000, "stableSamples": 2},
            )
            show("wait_for_stable", wait)
            print(json.dumps(wait.get("result"), indent=2))
            return

        if args.type:
            window, text = args.type
            observed = client.call("observe", {"windowId": window})
            show("observe", observed)
            if "error" in observed:
                return
            r = observed["result"]
            print(f"  observationId = {r['observationId']}")
            receipt = client.call(
                "type_text",
                {"observationId": r["observationId"], "text": text},
            )
            show("type_text", receipt)
            print(json.dumps(receipt.get("result"), indent=2))
            return

        print("no action selected; use --list / --observe / --click / --type")
    finally:
        client.close()


if __name__ == "__main__":
    sys.exit(main())