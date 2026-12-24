#!/usr/bin/env python3
"""T-07 の「LLM 変換待ちを挟む」条件用の OpenAI 互換スタブサーバ。

POST /v1/chat/completions を受け、ユーザープロンプト中の「読み: カタカナ」を
ひらがなに戻して {"candidates": [ひらがな]} として返す。
指定ミリ秒だけ遅延させて、モデル呼び出しの待ち時間を模擬する。

使い方:
    python tools/win/acceptance/stub_openai_server.py <port> <delay_ms> <logfile>

注意: これは実モデルではない。変換結果の質・実モデルの速度を測るものではなく、
「変換エンジン呼び出しを挟んだときの取りこぼし・同期」を確かめるための stub。
"""
import json
import re
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 18080
DELAY_MS = int(sys.argv[2]) if len(sys.argv) > 2 else 0
LOG = sys.argv[3] if len(sys.argv) > 3 else 'stub-openai.log'


def kata_to_hira(text: str) -> str:
    out = []
    for ch in text:
        code = ord(ch)
        if 0x30A1 <= code <= 0x30F6:
            out.append(chr(code - 0x60))
        else:
            out.append(ch)
    return ''.join(out)


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def _send(self, code, payload):
        data = json.dumps(payload, ensure_ascii=False).encode('utf-8')
        self.send_response(code)
        self.send_header('Content-Type', 'application/json; charset=utf-8')
        self.send_header('Content-Length', str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path.rstrip('/') in ('/v1/models', '/models'):
            self._send(200, {"object": "list", "data": [{"id": "stub-echo"}]})
        else:
            self._send(404, {"error": "not found"})

    def do_POST(self):
        length = int(self.headers.get('Content-Length', '0') or '0')
        raw = self.rfile.read(length)
        try:
            req = json.loads(raw.decode('utf-8'))
        except Exception:
            req = {}
        texts = []
        for msg in req.get('messages', []) or []:
            if isinstance(msg, dict) and isinstance(msg.get('content'), str):
                texts.append(msg['content'])
        match = re.search(r'読み:\s*([^\s\n]+)', '\n'.join(texts))
        reading = match.group(1) if match else ''
        candidate = kata_to_hira(reading)
        if DELAY_MS > 0:
            time.sleep(DELAY_MS / 1000.0)
        content = json.dumps({"candidates": [candidate] if candidate else []}, ensure_ascii=False)
        try:
            with open(LOG, 'a', encoding='utf-8') as f:
                f.write(json.dumps({"path": self.path, "reading_len": len(reading), "delay_ms": DELAY_MS},
                                   ensure_ascii=False) + '\n')
        except Exception:
            pass
        self._send(200, {
            "id": "stub", "object": "chat.completion",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": content},
                         "finish_reason": "stop"}],
        })


if __name__ == '__main__':
    ThreadingHTTPServer(('127.0.0.1', PORT), Handler).serve_forever()
