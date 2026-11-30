from hashlib import sha256
import os
from pathlib import Path
from tempfile import NamedTemporaryFile
from urllib.request import urlopen


MODEL_URL = (
    "https://huggingface.co/csukuangfj2/sherpa-onnx-supertonic-3-tts-int8-2026-05-11"
    "/resolve/cca5a0e6c96e1d2c720986bf7e75fcc81dee3ae4/"
)
MODEL_FILES = {
    "duration_predictor.int8.onnx": (3700147, "c3eb91414d5ff8a7a239b7fe9e34e7e2bf8a8140d8375ffb14718b1c639325db"),
    "text_encoder.int8.onnx": (36416150, "c7befd5ea8c3119769e8a6c1486c4edc6a3bc8365c67621c881bbb774b9902ff"),
    "vector_estimator.int8.onnx": (78400833, "20cd86fa5c6effedfda0e7cffe5b0569ca401c440a0c3a1d72bf39286c0db3fd"),
    "vocoder.int8.onnx": (25991073, "e923d60f53f95eb1ce235f1dc33ec56d9c057823c96fa6f8acf98f32b0da6152"),
    "tts.json": (8253, "42078d3aef1cd43ab43021f3c54f47d2d75ceb4e75f627f118890128b06a0d09"),
    "unicode_indexer.bin": (262144, "8402ca48e5189a8950138580b0fff64db6f072f24ac07cd54ba8b2fbb9883b30"),
    "voice.bin": (517168, "67d5209b0ee8ce6c74105ffbe12fe6a7628aea3b4ba2fcb308a4a67938a93ce8"),
}


def model_folder():
    return Path(os.environ.get("LOCALAPPDATA") or Path.home()) / "AgentSnitch" / "supertonic-3-int8"


def download_model(folder, status=lambda message: None):
    folder.mkdir(parents=True, exist_ok=True)
    for name, (size, checksum) in MODEL_FILES.items():
        destination = folder / name
        if destination.is_file() and destination.stat().st_size == size:
            continue
        status("Đang tải model giọng Việt (lần đầu, 139 MiB)…")
        temporary = None
        try:
            with NamedTemporaryFile(dir=folder, delete=False) as output:
                temporary = Path(output.name)
                digest = sha256()
                with urlopen(MODEL_URL + name + "?download=true", timeout=20) as response:
                    while chunk := response.read(1024 * 1024):
                        output.write(chunk)
                        digest.update(chunk)
                        if output.tell() > size:
                            raise OSError(f"Unexpected model file size: {name}")
                if output.tell() != size or digest.hexdigest() != checksum:
                    raise OSError(f"Model integrity check failed: {name}")
            temporary.replace(destination)
        finally:
            if temporary is not None:
                temporary.unlink(missing_ok=True)


class Voice:
    def __init__(self, folder, status=lambda message: None):
        import sherpa_onnx

        self.api = sherpa_onnx
        download_model(folder, status)
        status("Đang khởi động giọng Việt…")
        config = sherpa_onnx.OfflineTtsConfig(
            model=sherpa_onnx.OfflineTtsModelConfig(
                supertonic=sherpa_onnx.OfflineTtsSupertonicModelConfig(
                    *(str(folder / name) for name in MODEL_FILES)
                ),
                num_threads=2,
                provider="cpu",
            )
        )
        if not config.validate():
            raise RuntimeError("Invalid Supertonic model")
        self.engine = sherpa_onnx.OfflineTts(config)

    def synthesize(self, text, path):
        config = self.api.GenerationConfig()
        config.sid = 1
        config.speed = 1.08
        config.num_steps = 6
        config.extra = {"lang": "vi"}
        audio = self.engine.generate(text, config)
        samples = audio.samples
        if not len(samples) or not self.api.write_wave(str(path), samples, audio.sample_rate):
            raise RuntimeError("No audio generated")
        return len(samples) / audio.sample_rate
