import subprocess
import tempfile
from pathlib import Path


if __name__ == "__main__":
    root = Path(__file__).resolve().parent
    with tempfile.TemporaryDirectory() as temp:
        binary = Path(temp) / "pocket-test"
        subprocess.run([
            "clang", "-fobjc-arc", "-framework", "Foundation", "-framework", "AVFoundation",
            root / "pocket.m", root / "pocket_test.m", "-o", binary,
        ], check=True)
        subprocess.run([binary], check=True, timeout=200)
        print("Pocket TTS playback and cancellation passed against the local server.")
