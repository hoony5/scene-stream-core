
from http.server import BaseHTTPRequestHandler, HTTPServer


class ApprovalHandler(BaseHTTPRequestHandler):
    def setup(self):
        super().setup()
        self.connection.settimeout(2)

    def log_message(self, *_):
        pass

    def reply(self, status, value):
        payload = json.dumps(value, separators=(",", ":")).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def do_GET(self):
        if self.path == "/health":
            self.reply(200, {"status": "ok"})
        else:
            self.reply(404, {"error": "not_found"})

    def do_POST(self):
        if self.path != "/evaluations":
            self.reply(404, {"error": "not_found"})
            return
        if self.headers.get_content_type() != "application/json":
            self.reply(415, {"error": "unsupported_media_type"})
            return
        lengths = self.headers.get_all("Content-Length", [])
        if (len(lengths) != 1 or not lengths[0].isascii() or not lengths[0].isdecimal()
                or self.headers.get("Transfer-Encoding") is not None):
            self.reply(400, {"error": "invalid_body"})
            return
        length = lengths[0].lstrip("0") or "0"
        if len(length) > 4 or int(length) > 8192:
            self.reply(413, {"error": "body_too_large"})
            return
        try:
            body = self.rfile.read(int(length))
            if len(body) != int(length):
                raise ValueError("incomplete body")
            result = compute(json.loads(body.decode("utf-8")))
        except (ValueError, RecursionError, TimeoutError):
            self.reply(400, {"error": "invalid_evaluation"})
            return
        self.reply(200, result)


def make_server():
    return HTTPServer(("127.0.0.1", 0), ApprovalHandler)


if __name__ == "__main__":
    with make_server() as server:
        print(json.dumps({"port": server.server_port}), flush=True)
        server.serve_forever()
