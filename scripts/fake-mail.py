#!/usr/bin/env python3
"""本地假邮件服务器：用来在没有真实邮箱的情况下验证发信 / 收信链路。

做的事情很有限，但足够覆盖我们自己的代码：
- SMTP（127.0.0.1:2525，明文 + AUTH LOGIN/PLAIN）：收下整封信写到 /tmp/macrpa-fake-mail.eml
- IMAP（127.0.0.1:1430，明文）：LOGIN / SELECT / UID SEARCH / UID FETCH / LOGOUT

用法：
    python3 scripts/fake-mail.py            # 前台跑，Ctrl-C 退出

然后：
    cargo test -p macrpa-core mail_local -- --ignored --nocapture

为什么不做成 Rust 测试里的内嵌服务：这两百行 Python 比在测试里手写
TCP 线程池可读得多，而且它还能当"调试真实账号之前的对照组"用。
"""
from __future__ import annotations

import socketserver
import threading
import base64
import sys

SMTP_PORT = 2525
IMAP_PORT = 1430
OUT_FILE = "/tmp/macrpa-fake-mail.eml"

# 两封假邮件：一封纯文本（base64 正文），一封 multipart/alternative。
# 主题都用 RFC 2047 编码，用来验证解码。
MAIL_101 = (
    b"From: =?UTF-8?B?5byg5LiJ?= <boss@example.com>\r\n"
    b"To: me@example.com\r\n"
    b"Subject: =?UTF-8?B?5pyI5bqm5oql6KGo?=\r\n"
    b"Date: Wed, 22 Oct 2026 09:30:00 +0800\r\n"
    b"Content-Type: text/plain; charset=UTF-8\r\n"
    b"Content-Transfer-Encoding: base64\r\n"
    b"\r\n"
    b"5LuZ5Lu25piv5oql6KGo77yM6K+35p+l5pS244CC\r\n"
)

MAIL_102 = (
    b"From: noreply@example.com\r\n"
    b"To: me@example.com\r\n"
    b"Subject: =?UTF-8?B?6aqM6K+B56CB?=\r\n"
    b"Date: Wed, 22 Oct 2026 10:00:00 +0800\r\n"
    b'Content-Type: multipart/alternative; boundary="XX"\r\n'
    b"\r\n"
    b"--XX\r\n"
    b"Content-Type: text/plain; charset=UTF-8\r\n"
    b"\r\n"
    b"\xe9\xaa\x8c\xe8\xaf\x81\xe7\xa0\x81\xef\xbc\x9a8821\r\n"
    b"--XX\r\n"
    b"Content-Type: text/html; charset=UTF-8\r\n"
    b"\r\n"
    b"<p>\xe9\xaa\x8c\xe8\xaf\x81\xe7\xa0\x81\xef\xbc\x9a<b>8821</b></p>\r\n"
    b"--XX--\r\n"
)

MAILS = {101: MAIL_101, 102: MAIL_102}


class SmtpHandler(socketserver.StreamRequestHandler):
    def reply(self, text: str) -> None:
        self.wfile.write((text + "\r\n").encode())
        self.wfile.flush()

    def handle(self) -> None:
        self.reply("220 fake-smtp ready")
        authed = False
        while True:
            line = self.rfile.readline()
            if not line:
                return
            cmd = line.decode("utf-8", "replace").strip()
            upper = cmd.upper()
            print(f"[smtp] < {cmd[:40]}", flush=True)

            if upper.startswith("EHLO") or upper.startswith("HELO"):
                # 声明支持 AUTH，curl 才会尝试认证
                self.wfile.write(
                    b"250-fake-smtp\r\n250-AUTH LOGIN PLAIN\r\n250-SIZE 10485760\r\n250 OK\r\n"
                )
                self.wfile.flush()
            elif upper.startswith("AUTH LOGIN"):
                self.reply("334 VXNlcm5hbWU6")  # Username:
                user = base64.b64decode(self.rfile.readline().strip() or b"")
                self.reply("334 UGFzc3dvcmQ6")  # Password:
                pwd = base64.b64decode(self.rfile.readline().strip() or b"")
                if user and pwd:
                    authed = True
                    self.reply("235 Authentication successful")
                else:
                    self.reply("535 Authentication failed")
            elif upper.startswith("AUTH PLAIN"):
                # curl 不带初始响应时，先发 "334 " 再等客户端把凭据单独发来
                parts = cmd.split(" ", 2)
                if len(parts) < 3:
                    self.reply("334 ")
                    _ = self.rfile.readline()
                authed = True
                self.reply("235 Authentication successful")
            elif upper.startswith("MAIL FROM"):
                self.reply("250 OK" if authed else "530 Authentication required")
            elif upper.startswith("RCPT TO"):
                self.reply("250 OK")
            elif upper == "DATA":
                self.reply("354 End data with <CR><LF>.<CR><LF>")
                chunks = []
                while True:
                    l = self.rfile.readline()
                    if not l:
                        return
                    if l in (b".\r\n", b".\n"):
                        break
                    if l.startswith(b".."):
                        l = l[1:]
                    chunks.append(l)
                data = b"".join(chunks)
                with open(OUT_FILE, "wb") as f:
                    f.write(data)
                print(f"[smtp] 收到 {len(data)} 字节 → {OUT_FILE}", flush=True)
                self.reply("250 OK queued")
            elif upper == "QUIT":
                self.reply("221 Bye")
                return
            elif upper == "RSET":
                self.reply("250 OK")
            elif upper == "NOOP":
                self.reply("250 OK")
            else:
                self.reply("250 OK")


class ImapHandler(socketserver.StreamRequestHandler):
    def reply(self, text: str) -> None:
        self.wfile.write(text.encode())
        self.wfile.flush()

    def handle(self) -> None:
        self.reply("* OK fake-imap ready\r\n")
        while True:
            line = self.rfile.readline()
            if not line:
                return
            cmd = line.decode("utf-8", "replace").strip()
            if not cmd:
                continue
            tag, _, rest = cmd.partition(" ")
            upper = rest.upper()

            if upper.startswith("LOGIN"):
                # 密码写死成 secret：用错密码能测到"登录被拒"这条路径
                if '"secret"' in rest:
                    self.reply(f"{tag} OK LOGIN completed\r\n")
                else:
                    self.reply(f"{tag} NO [AUTHENTICATIONFAILED] bad credentials\r\n")
            elif upper.startswith("SELECT") or upper.startswith("EXAMINE"):
                self.reply(f"* 2 EXISTS\r\n{tag} OK [READ-WRITE] SELECT completed\r\n")
            elif upper.startswith("UID SEARCH"):
                if "UNSEEN" in upper:
                    self.reply(f"* SEARCH 101 102\r\n{tag} OK SEARCH completed\r\n")
                elif "SUBJECT" in upper:
                    self.reply(f"* SEARCH 102\r\n{tag} OK SEARCH completed\r\n")
                else:
                    self.reply(f"* SEARCH 101 102\r\n{tag} OK SEARCH completed\r\n")
            elif upper.startswith("UID FETCH"):
                # 从 "UID FETCH 102,101 (BODY.PEEK[])" 里取出 uid 列表
                m = rest.split(" ", 2)
                uids = [int(x) for x in m[2].split(" ")[0].split(",") if x.isdigit()]
                for i, uid in enumerate(uids, start=1):
                    body = MAILS.get(uid, b"Subject: unknown\r\n\r\n(no body)\r\n")
                    prefix = f"* {i} FETCH (UID {uid} BODY[] {{{len(body)}}}\r\n"
                    self.wfile.write(prefix.encode())
                    self.wfile.write(body)
                    self.reply("\r\n)\r\n")
                self.reply(f"{tag} OK FETCH completed\r\n")
            elif upper.startswith("LOGOUT"):
                self.reply(f"* BYE\r\n{tag} OK LOGOUT completed\r\n")
                return
            elif upper.startswith("CAPABILITY"):
                self.reply(f"* CAPABILITY IMAP4rev1\r\n{tag} OK done\r\n")
            elif upper.startswith("NOOP"):
                self.reply(f"{tag} OK done\r\n")
            else:
                self.reply(f"{tag} BAD unsupported command\r\n")


def serve(handler, port: int, name: str) -> None:
    socketserver.ThreadingTCPServer.allow_reuse_address = True
    server = socketserver.ThreadingTCPServer(("127.0.0.1", port), handler)
    server.daemon_threads = True
    print(f"[{name}] 127.0.0.1:{port} 已就绪", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    threading.Thread(target=serve, args=(ImapHandler, IMAP_PORT, "imap"), daemon=True).start()
    try:
        serve(SmtpHandler, SMTP_PORT, "smtp")
    except KeyboardInterrupt:
        print("\n退出", flush=True)
        sys.exit(0)
