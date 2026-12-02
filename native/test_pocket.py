import io
import struct
import subprocess
import tempfile
import threading
import wave
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs


def silent_wave():
    buffer = io.BytesIO()
    with wave.open(buffer, "wb") as stream:
        stream.setparams((1, 2, 24000, 0, "NONE", ""))
        stream.writeframes(bytes(4800))
    audio = bytearray(buffer.getvalue())
    struct.pack_into("<I", audio, 4, 2_000_000_036)
    struct.pack_into("<I", audio, 40, 2_000_000_000)
    return audio


class Fixture(BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"])).decode()
        fields = parse_qs(body)
        if self.path != "/tts" or set(fields) != {"text"}:
            self.server.unexpected_request = True
            self.send_error(404)
            return
        text, = fields["text"]
        if text == "redirect":
            self.send_response(307)
            self.send_header("Location", "/elsewhere")
            self.end_headers()
            return
        if text not in {"Mali, olá & +?", "cancel", "invalid"}:
            self.send_error(400)
            return
        audio = b"invalid WAV" if text == "invalid" else silent_wave()
        self.send_response(200)
        self.send_header("Content-Type", "audio/wav")
        self.send_header("Content-Length", str(len(audio)))
        self.end_headers()
        if text != "cancel":
            self.wfile.write(audio)

    def log_message(self, *_):
        pass


if __name__ == "__main__":
    root = Path(__file__).resolve().parent
    with tempfile.TemporaryDirectory() as temp, ThreadingHTTPServer(("127.0.0.1", 7984), Fixture) as server:
        binary = Path(temp) / "pocket-test"
        subprocess.run(["clang", "-fobjc-arc", "-framework", "Foundation", "-framework", "AVFoundation",
                        root / "pocket.m", root / "pocket_test.m", "-o", binary], check=True)
        server.unexpected_request = False
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            subprocess.run([binary], check=True, timeout=30)
            assert not server.unexpected_request, "A local reply request followed a redirect"
        finally:
            server.shutdown()
        print("Pocket TTS playback, cancellation, invalid audio and redirects passed.")
