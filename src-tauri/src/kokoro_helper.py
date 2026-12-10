# Run by the app to use Kokoro, a text-to-speech model, on this computer (speech.rs). The app writes this
# file again whenever it differs from its own copy, so changes made here are lost.
#
#   check                                       print what this Python has, as JSON
#   voices                                      print the voices the voices file holds, as JSON
#   speak --model M --voice V [--speed S] --output F
#                                               read the text from standard input, write it spoken as a WAV file
#   install [--model M]                         what the user runs once, in a terminal: a private Python
#                                               environment next to this file, kokoro-onnx in it, then `download`
#   download [--model M]                        what the user runs once, in a terminal: the model and the voices
#
# Exit status: 0 done, 2 the model is not on this computer, 3 the voice can't be used, 1 anything else (a
# sentence on stderr). The app never installs or downloads anything itself: `install` and `download` are
# run by the user, and every file they fetch is checked against the checksum written below.
import hashlib
import json
import os
import subprocess
import sys
import urllib.request
import zipfile
from pathlib import Path

for stream in (sys.stdout, sys.stderr):
    try:
        stream.reconfigure(encoding="utf-8")
    except Exception:
        pass

HERE = Path(__file__).resolve().parent
MODELS_DIR = HERE / "kokoro"
ENV_DIR = HERE / "kokoro-env"
# (The environment variable is for the app's own tests: what is fetched is checked against the checksums below.)
RELEASE = os.environ.get("MALLEABLE_KOKORO_RELEASE", "https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0/")

# What the screen offers: the name, the file, how big it is to fetch, who it suits. The sizes and
# checksums are those of the files published with kokoro-onnx (December 2026).
MODELS = [
    {
        "name": "kokoro-v1.0",
        "file": "kokoro-v1.0.onnx",
        "size": 325532387,
        "sha256": "7d5df8ecf7d4b1878015a32686053fd0eebe2bc377234608764cc0ef3636a6c5",
        "mb": 326,
        "suits": "The best sound",
    },
    {
        "name": "kokoro-v1.0.int8",
        "file": "kokoro-v1.0.int8.onnx",
        "size": 92361271,
        "sha256": "6e742170d309016e5891a994e1ce1559c702a2ccd0075e67ef7157974f6406cb",
        "mb": 92,
        "suits": "A quarter of the size and quicker, a little rougher",
    },
]
VOICES = {
    "file": "voices-v1.0.bin",
    "size": 28214398,
    "sha256": "bca610b8308e8d99f32e6fe4197e7ec01679264efed0cac9140fe9c29f1fbf7d",
}
DEFAULT_MODEL = MODELS[0]["name"]

# The first letter of a voice's name says its language (af_heart: American English, female). Japanese (j) and
# Mandarin (z) need more packages than this app asks for, so they are not offered.
LANGUAGES = {"a": "en-us", "b": "en-gb", "e": "es", "f": "fr-fr", "h": "hi", "i": "it", "p": "pt-br"}


def fail(code, message):
    print(message, file=sys.stderr)
    sys.exit(code)


def model_named(name):
    for entry in MODELS:
        if entry["name"] == name:
            return entry
    fail(1, f"{name!r} is not a model this app knows. Choose one of: {', '.join(m['name'] for m in MODELS)}")


def voice_names(path=None):
    """The voices a voices file holds. It is a zip of one array a voice, so no package is needed to list them."""
    path = path or MODELS_DIR / VOICES["file"]
    with zipfile.ZipFile(path) as bundle:
        return sorted(n[: -len(".npy")] for n in bundle.namelist() if n.endswith(".npy"))


def usable_voices():
    """The voices this app can read in: those of a language it knows."""
    return [name for name in voice_names() if name[:1] in LANGUAGES]


def check():
    info = {
        "python": ".".join(str(n) for n in sys.version_info[:3]),
        "installed": False,
        "version": "",
        "models": [{"name": m["name"], "mb": m["mb"], "suits": m["suits"], "downloaded": (MODELS_DIR / m["file"]).is_file()} for m in MODELS],
        "voices": [],
    }
    try:
        import importlib.metadata

        import kokoro_onnx  # noqa: F401

        info["installed"] = True
        info["version"] = importlib.metadata.version("kokoro-onnx")
    except Exception:
        pass
    try:
        info["voices"] = usable_voices()
    except Exception:
        pass
    print(json.dumps(info))


def voices():
    try:
        print(json.dumps(usable_voices()))
    except Exception:
        fail(2, "the voices file is not on this computer")


def write_wav(path, audio, rate):
    import wave

    import numpy as np

    pcm = (np.clip(np.asarray(audio, dtype="float32"), -1.0, 1.0) * 32767).astype("<i2")
    with wave.open(str(path), "wb") as out:
        out.setnchannels(1)
        out.setsampwidth(2)
        out.setframerate(rate)
        out.writeframes(pcm.tobytes())


def speak(model, voice, speed, output):
    text = sys.stdin.read().strip()
    if not text:
        fail(1, "there is no text to read")
    entry = model_named(model)
    model_path, voices_path = MODELS_DIR / entry["file"], MODELS_DIR / VOICES["file"]
    if not (model_path.is_file() and voices_path.is_file()):
        fail(2, "the model is not on this computer")
    try:
        names = voice_names(voices_path)
    except Exception:
        fail(1, "the voices file can't be read")
    if voice not in names:
        fail(3, f"{voice!r} is not one of this model's voices")
    language = LANGUAGES.get(voice[:1])
    if language is None:
        fail(3, f"{voice!r} speaks a language this app can't read yet. Choose another voice")
    try:
        import kokoro_onnx
    except ImportError:
        fail(1, "kokoro-onnx is not installed for this Python")
    try:
        engine = kokoro_onnx.Kokoro(str(model_path), str(voices_path))
        audio, rate = engine.create(text, voice=voice, speed=speed, lang=language)
        write_wav(output, audio, rate)
    except Exception as e:
        fail(1, f"{type(e).__name__}: {e}")


# ---------------------------------------------------------------- what the user runs, once

def sha256_of(path):
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def fetch(entry):
    """Fetch one file into the models folder, showing how far it has got, and keep it only if it is the file expected."""
    dest = MODELS_DIR / entry["file"]
    if dest.is_file() and sha256_of(dest) == entry["sha256"]:
        print(f"{entry['file']}: already here", flush=True)
        return
    MODELS_DIR.mkdir(parents=True, exist_ok=True)
    part = dest.with_name(dest.name + ".part")
    request = urllib.request.Request(RELEASE + entry["file"], headers={"User-Agent": "malleable-notes-kokoro-helper"})
    digest, got, shown = hashlib.sha256(), 0, -1
    try:
        with urllib.request.urlopen(request, timeout=60) as response, open(part, "wb") as out:
            total = int(response.headers.get("Content-Length") or entry["size"])
            for block in iter(lambda: response.read(1 << 20), b""):
                out.write(block)
                digest.update(block)
                got += len(block)
                percent = got * 100 // total
                if percent != shown and percent % 5 == 0:
                    shown = percent
                    print(f"{entry['file']}: {percent}% ({got // 1_000_000} of {total // 1_000_000} MB)", flush=True)
    except Exception as e:
        part.unlink(missing_ok=True)
        fail(1, f"couldn't fetch {entry['file']}: {type(e).__name__}: {e}")
    if digest.hexdigest() != entry["sha256"]:
        part.unlink(missing_ok=True)
        fail(1, f"{entry['file']} is not the file this app expects (its checksum is different), so it was not kept")
    os.replace(part, dest)
    print(f"{entry['file']}: saved", flush=True)


def download(model):
    fetch(model_named(model))
    fetch({"file": VOICES["file"], "size": VOICES["size"], "sha256": VOICES["sha256"]})
    print(f"Done. The files are in {MODELS_DIR}", flush=True)


def environment_python():
    return ENV_DIR / ("Scripts/python.exe" if os.name == "nt" else "bin/python")


def install(model):
    python = environment_python()
    if not python.is_file():
        print(f"Making a private Python environment in {ENV_DIR}", flush=True)
        if subprocess.call([sys.executable, "-m", "venv", str(ENV_DIR)]) != 0:
            fail(1, "couldn't make the environment")
    print("Installing kokoro-onnx into it", flush=True)
    if subprocess.call([str(python), "-m", "pip", "install", "--upgrade", "kokoro-onnx"]) != 0:
        fail(1, "couldn't install kokoro-onnx")
    download(model)
    print("Everything is in place. Go back to the app and choose Check again.", flush=True)


def main(argv):
    command, rest = (argv[:1] or [""])[0], argv[1:]
    options = {}
    while rest[:1] and rest[0].startswith("--") and len(rest) >= 2:
        options[rest[0][2:]] = rest[1]
        rest = rest[2:]
    if command == "check" and not rest:
        return check()
    if command == "voices" and not rest:
        return voices()
    if command in ("install", "download") and not rest:
        return (install if command == "install" else download)(options.get("model", DEFAULT_MODEL))
    if command == "speak" and not rest and options.get("model") and options.get("voice") and options.get("output"):
        try:
            speed = float(options.get("speed", "1.0"))
        except ValueError:
            fail(1, "the speed has to be a number")
        if not 0.5 <= speed <= 2.0:
            fail(1, "the speed has to be between 0.5 and 2")
        return speak(options["model"], options["voice"], speed, options["output"])
    fail(1, "usage: check | voices | speak --model M --voice V [--speed S] --output FILE | install [--model M] | download [--model M]")


main(sys.argv[1:])
