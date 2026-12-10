# Run by the app to use the faster-whisper package on this computer (voice.rs). The app writes this
# file again whenever it differs from its own copy, so changes made here are lost.
#
#   check                                  print what this Python has, as JSON
#   transcribe --model M [--language L] F  print the text of the recording F
#
# Exit status: 0 done, 2 the model is not on this computer, 1 anything else (a sentence on stderr).
# Nothing is ever downloaded from here: a model is fetched once, by hand, as the Local Models screen says.
import json
import os
import sys

os.environ.setdefault("HF_HUB_DISABLE_PROGRESS_BARS", "1")
os.environ.setdefault("HF_HUB_DISABLE_TELEMETRY", "1")

for stream in (sys.stdout, sys.stderr):
    try:
        stream.reconfigure(encoding="utf-8")
    except Exception:
        pass

# The models the screen offers, so that it can say which are already downloaded.
KNOWN = [
    "tiny", "tiny.en", "base", "base.en", "small", "small.en", "medium", "medium.en",
    "large-v3", "large-v3-turbo", "distil-large-v3", "distil-medium.en", "distil-small.en",
]


def fail(code, message):
    print(message, file=sys.stderr)
    sys.exit(code)


def check():
    try:
        import faster_whisper
    except ImportError:
        fail(1, "faster-whisper is not installed for this Python")
    cached = []
    for name in KNOWN:
        try:
            faster_whisper.download_model(name, local_files_only=True)
            cached.append(name)
        except Exception:
            pass
    print(json.dumps({"version": getattr(faster_whisper, "__version__", ""), "cached": cached}))


def listen(faster_whisper, where, language, path, device, compute_type):
    engine = faster_whisper.WhisperModel(where, device=device, compute_type=compute_type)
    segments, _ = engine.transcribe(
        path,
        language=language or None,
        vad_filter=True,
        condition_on_previous_text=False,
    )
    # `segments` is a generator: the model does its work, and can fail, only as it is read.
    return " ".join(segment.text.strip() for segment in segments).strip()


def has_graphics_card():
    try:
        import ctranslate2

        return ctranslate2.get_cuda_device_count() > 0
    except Exception:
        return False


def transcribe(model, language, path):
    try:
        import faster_whisper
    except ImportError:
        fail(1, "faster-whisper is not installed for this Python")
    try:
        where = faster_whisper.download_model(model, local_files_only=True)
    except Exception:
        fail(2, "model not on this computer")
    try:
        # "auto" uses an NVIDIA graphics card when there is one.
        text = listen(faster_whisper, where, language, path, "auto", "auto")
    except Exception as first:
        if not has_graphics_card():
            fail(1, f"{type(first).__name__}: {first}")
        # The card is there but can't be used, most often because CUDA's libraries (cublas, cudnn) are not
        # installed. Say so, and do it on the processor instead of not at all.
        try:
            text = listen(faster_whisper, where, language, path, "cpu", "int8")
        except Exception as e:
            fail(1, f"{type(e).__name__}: {e} (the graphics card was tried first: {first})")
    print(text)


def main(argv):
    if argv[:1] == ["check"]:
        return check()
    if argv[:1] == ["transcribe"] and len(argv) >= 4:
        rest, model, language = argv[1:], "", ""
        while rest[:1] in (["--model"], ["--language"]) and len(rest) >= 2:
            if rest[0] == "--model":
                model = rest[1]
            else:
                language = rest[1]
            rest = rest[2:]
        if model and len(rest) == 1:
            return transcribe(model, language, rest[0])
    fail(1, "usage: check | transcribe --model M [--language L] FILE")


main(sys.argv[1:])
