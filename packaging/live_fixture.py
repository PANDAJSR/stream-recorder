"""Serve a generated FLV at its media pace for the Windows recording test."""

import http.server
import sys
import time

path = sys.argv[1]
port = int(sys.argv[2])


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path != "/live/smoke.flv":
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", "video/x-flv")
        self.end_headers()

        try:
            with open(path, "rb") as fixture:
                self.wfile.write(fixture.read(13))
                started = time.monotonic()
                while len(tag := fixture.read(11)) == 11:
                    size = int.from_bytes(tag[1:4], "big")
                    timestamp = int.from_bytes(tag[7:8] + tag[4:7], "big")
                    delay = started + timestamp / 1000 - time.monotonic()
                    if delay > 0:
                        time.sleep(delay)
                    self.wfile.write(tag + fixture.read(size + 4))
        except (BrokenPipeError, ConnectionResetError):
            pass


http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler).serve_forever()
