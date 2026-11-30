# Agent Snitch · Tắc Kè Mách Lẻo — Plan

## 1. Sản phẩm là gì

Một nhân vật nhỏ (Tắc Kè) nổi trên màn hình, theo dõi AI agent đang làm việc (trước mắt là Claude Code) và **kể lại bằng giọng Việt** theo kiểu hóng hớt, cà khịa — để người dùng không phải nhìn terminal liên tục.

**Ràng buộc giữ nguyên:**
- Không can thiệp vào agent, không sửa cấu hình của agent khi chạy mặc định.
- 0 token: không gọi LLM, không gửi transcript ra ngoài. Giọng tổng hợp cục bộ.
- Cài 1 bước, không bắt người dùng cài Python/Ollama.

**Ràng buộc sửa lại cho đúng thực tế** (số đo ở mục 2):

| Mục tiêu cũ | Thực tế | Mục tiêu mới |
| :--- | :--- | :--- |
| RAM < 30 MB | Model giọng Supertonic chiếm ~200 MB khi nạp, ~330 MB khi đang đọc. Ngôn ngữ nào cũng vậy. | **< 30 MB khi im lặng** (gỡ model sau vài phút rảnh), ~350 MB lúc đang nói. |
| Bộ cài 30–50 MB | Model 139 MiB tải lần đầu. | App **< 20 MB**, model tải riêng một lần (có checksum), báo rõ trên giao diện. |
| Edge-TTS | API không chính thức, gửi text ra ngoài. | Bỏ. Dự phòng bằng giọng có sẵn của Windows (nếu máy có giọng Việt). |

---

## 2. Đánh giá khả thi (đo ngày 30/11/2026)

**Kết luận: khả thi, MVP Python đã chạy được.** Rủi ro chính không nằm ở hiệu năng mà ở việc phát hành và độ bền của nguồn dữ liệu.

### Số đo giọng Supertonic 3 (int8, sherpa-onnx 2.0.3, CPU, 2 luồng)

| Bước | Thời gian | RAM (working set) |
| :--- | :--- | :--- |
| Python trống | — | 12 MB |
| Nạp model | 0,7 s | 205 MB |
| Đọc câu demo 8,5 s audio | 1,0–2,5 s (RTF 0,12–0,30) | 290–340 MB |

Đo trên máy 24 luồng; máy yếu chưa đo. Độ trễ ~1–2,5 s chấp nhận được cho một bản tin.

**Ý nghĩa:** phần Python chỉ chiếm ~12–25 MB trong ~340 MB. **Viết lại bằng Rust không làm giọng đọc nhanh hơn hay nhẹ hơn đáng kể**, vì phần nặng là ONNX Runtime (C++) — Python và Rust đều gọi cùng một thư viện.

### Rủi ro & vấn đề tìm thấy

| # | Vấn đề | Mức | Hướng xử lý |
| :--- | :--- | :--- | :--- |
| R1 | Định dạng transcript JSONL của Claude Code là nội bộ, không có tài liệu, có thể đổi bất kỳ lúc nào. | Cao | Parser chịu lỗi (đang làm tốt). Thêm kênh **Claude Code hooks** (có tài liệu chính thức) làm tùy chọn ổn định. Bộ test mẫu từ transcript thật để phát hiện khi format đổi. |
| R2 | Bỏ sót **subagent**: transcript subagent nằm ở `projects/<dự án>/<phiên>/subagents/*.jsonl`, nhưng app chỉ quét `*/*.jsonl`. | Trung bình | Quét thêm thư mục subagents; kể kiểu "Claude sai đàn em đi lục mã". |
| R3 | File `.exe` đóng gói bằng PyInstaller hay bị Windows Defender/antivirus báo nhầm; file không ký số bị SmartScreen chặn. | Cao (khi phát hành) | Chuyển sang binary native (Rust) + ký số code signing. |
| R4 | Overlay Tkinter dùng màu trong suốt (`#ff00ff`) nên viền ảnh PNG bị răng cưa/viền hồng. | Thấp | Cửa sổ layered Win32 với alpha từng pixel (`UpdateLayeredWindow`). |
| R5 | Quét tất cả file transcript mỗi 0,5 s; tổng hợp giọng chạy chung luồng với bộ đọc nên khi đang tổng hợp thì không đọc sự kiện. | Thấp | Theo dõi file bằng sự kiện hệ thống (ReadDirectoryChangesW) + poll dự phòng; tách luồng giọng. |
| R6 | Cursor/Windsurf không ghi transcript dạng file đơn giản (Cursor lưu trong SQLite `state.vscdb`). | Trung bình | Ưu tiên agent CLI có JSONL trước: **Codex CLI** (`~/.codex/sessions`), Gemini CLI. Cursor để sau. |
| R7 | Model 139 MB giữ trong RAM cả khi im lặng. | Trung bình | Gỡ model sau ~5 phút rảnh, nạp lại mất ~0,7 s. |

---

## 3. Có nên viết bằng Rust?

**Có — nhưng vì phát hành và trải nghiệm, không phải vì hiệu năng.**

| Lý do thật để chọn Rust | Không phải lý do |
| :--- | :--- |
| Binary native nhỏ, khởi động tức thì, ít bị antivirus báo nhầm hơn PyInstaller (R3). Vẫn phát qua trình quản lý gói (Giai đoạn 4) chứ không phát `.exe` tải bằng trình duyệt. | "Rust nhanh hơn" — phần nặng (TTS) là ONNX Runtime, ngôn ngữ nào cũng như nhau. |
| Gọi Win32 trực tiếp qua crate `windows`: overlay alpha mượt (R4), menu, khay hệ thống. | RAM khi nói — vẫn ~300+ MB vì model. |
| RAM khi rảnh thấp thật sự (vài MB) khi đã gỡ model — Python không xuống dưới ~25 MB được. | |
| Phát audio thẳng từ bộ nhớ (`rodio`/`cpal`), bỏ file WAV tạm. | |
| Dễ làm bản macOS sau này. | |

**Không dùng Tauri** cho overlay: Tauri chạy WebView2, riêng nó đã tốn ~80–150 MB RAM, ngược với mục tiêu nhẹ. Dùng Win32 thuần (hoặc `winit` + `tiny-skia`).

**Cái giá phải trả:** viết lại ~500 dòng Python (khoảng 1–2 tuần làm bán thời gian). Phần gọi sherpa-onnx từ Rust đã kiểm chứng xong ở Giai đoạn 0.

**Nếu không muốn đổi ngôn ngữ:** giữ Python, đóng gói bằng Nuitka thay PyInstaller và ký số. Ít việc hơn, nhưng không giải quyết R4 và RAM khi rảnh.

---

## 4. Kiến trúc mới (Rust)

```
agent-snitch/
├─ crates/
│  ├─ snitch-core/     # thuần logic, không I/O: parse sự kiện, gom tin (Announcer), soạn lời (Commentator)
│  ├─ snitch-sources/  # nguồn sự kiện: Claude transcript, Claude hooks, Codex CLI… (trait Source)
│  ├─ snitch-voice/    # trait Voice: Supertonic (sherpa-onnx C API) | giọng Windows dự phòng
│  └─ snitch-app/      # overlay Win32, menu, khay hệ thống, phát audio, cấu hình
└─ lines/vi.toml       # câu mở đầu / sự kiện / cà khịa — tách khỏi code để dễ sửa, dễ thêm "tính cách"
```

**Luồng xử lý:** `Source` (luồng theo dõi file) → kênh sự kiện → `Announcer` (gom, hạ ưu tiên, chống trùng) → `Commentator` → luồng giọng (tổng hợp + phát) → overlay nhún khi nói.

**Nguyên tắc:**
- `snitch-core` không phụ thuộc Windows → test nhanh, dùng lại cho macOS.
- Hành vi phải khớp bản Python: chuyển 6 bài test hiện có sang Rust trước khi viết logic.
- Bản Python giữ làm bản tham chiếu, **đóng băng tính năng** cho tới khi Rust đạt ngang bằng.

---

## 5. Lộ trình

### Giai đoạn 0 — Spike kiểm chứng · ✅ **ĐẠT (30/11/2026) → đi tiếp bằng Rust**
Mã: [`spike/tts`](spike/tts/src/main.rs). Dùng crate chính thức `sherpa-onnx` 2.0.3 (link tĩnh cả ONNX Runtime) + `rodio` 0.23. Rust 1.100.1, MSVC Build Tools 2022.

| Tiêu chí | Kết quả |
| :--- | :--- |
| Giọng giống bản Python | ✅ Cùng số mẫu (375 873 @ 44,1 kHz), độ lớn tương đương. Từng mẫu khác nhau vì model sinh nhiễu ngẫu nhiên — chính Python đọc 2 lần cũng khác nhau cỡ đó. |
| Binary nhỏ | ✅ **19 MB, một file, không cần DLL** (Python + PyInstaller: 27 MiB). |
| Tốc độ | Nạp 0,6 s; đọc 1,1–2,5 s cho 8,5 s audio — y như Python (đúng dự đoán: phần nặng là ONNX Runtime). |
| RAM khi nói | ~330 MB working set — y như Python. |
| RAM khi rảnh (gỡ model) | ✅ **17 MiB private**, working set về ~0 sau `SetProcessWorkingSetSize`; đang phát tiếng: 21 MiB. Nạp lại mất 0,85 s. |
| Phát từ bộ nhớ | ✅ `rodio` phát thẳng mảng mẫu, không cần file WAV tạm. |

**Còn lưu ý:**
- Linker cảnh báo `LNK4098` (xung đột thư viện C runtime `LIBCMT`). Chưa thấy ảnh hưởng; cần xử lý khi làm bản thật (thêm `/NODEFAULTLIB:libcmt` hoặc build dạng `+crt-static`).
- Lúc build, `sherpa-onnx-sys` tải thư viện native từ GitHub Releases của k2-fsa. Khi build trên CI nên cache/pin bản tải này.
- Chưa thử chạy với mạng bị chặn (code chỉ đọc model từ đĩa, không gọi mạng).

### Giai đoạn 1 — Lõi logic (3–4 ngày)
- `snitch-core`: `Activity`, `Batch`, `Announcer`, `Commentator`, nhận diện lệnh test.
- `snitch-sources`: đọc transcript Claude (offset, dòng dở dang, bỏ dòng > 1 MiB, bỏ lịch sử cũ) + **subagents** (R2), theo dõi bằng crate `notify` + poll dự phòng (R5).
- Chuyển 6 bài test Python sang Rust, thêm test từ vài transcript thật đã lược bớt nội dung.

### Giai đoạn 2 — App Windows (3–4 ngày)
- Overlay layered window alpha từng pixel, kéo thả, nhún khi nói, menu chuột phải (Nghe thử, 4 công tắc, trạng thái giọng, Thoát).
- Luồng giọng riêng; gỡ model khi rảnh (R7); tải model có checksum + báo tiến độ.
- Lưu cấu hình (vị trí, công tắc) vào `%APPDATA%\AgentSnitch\config.toml`.

### Giai đoạn 3 — Đo & tinh chỉnh (song song với dùng hằng ngày)
- Đo trên phiên Claude dài: độ trễ từ lúc ghi transcript tới lúc nói, CPU/RAM rảnh và khi nói, trên máy yếu (4 luồng).
- Gom chuỗi sự kiện thành một bản tin có diễn biến (test lỗi → sửa tệp → chạy lại → qua). Im lặng khi không có gì mới.
- Không kết luận "agent bị treo" chỉ vì thiếu hoạt động.

### Giai đoạn 4 — Phát hành mã nguồn mở, không ký số (2–3 ngày)
- Không phát file `.exe` để tải bằng trình duyệt (bị SmartScreen cảnh báo). Phát qua trình quản lý gói, file tải về không bị đánh dấu "từ Internet":
  - **PyPI qua `maturin` (`bindings = "bin"`)**: đóng binary Rust thành gói, người dùng gõ `uv tool install agent-snitch`. Đẩy lên bằng Trusted Publishing từ GitHub Actions.
  - **Scoop / winget** (manifest trỏ tới GitHub Releases); `cargo install` / `cargo binstall` cho dev Rust.
- Build trên GitHub Actions để ai cũng kiểm được bản phát hành build từ commit nào.
- Tùy chọn sau: xin ký số miễn phí qua SignPath Foundation (chương trình cho dự án mã nguồn mở).
- Tùy chọn chạy cùng Windows. README ngắn: cài, tắt/bật, quyền riêng tư (không gửi gì ra ngoài).

### Giai đoạn 5 — Mở rộng
1. Claude Code **hooks** làm kênh tùy chọn ổn định (R1).
2. **Codex CLI**, Gemini CLI (JSONL, dễ).
3. Nhiều "tính cách" giọng/lời trong `lines/*.toml`; bộ lời tiếng Anh.
4. macOS.
5. Cursor/Windsurf (khó, để cuối).
6. Chế độ "AI bình luận tự do" (API key / Ollama) — chỉ khi người dùng tự bật. Thử Gemma 270M trước đây cho lời lệch ngữ cảnh, nên không ưu tiên.

---

## 6. Đã làm (bản Python — giữ làm tham chiếu)

- **Theo dõi Claude Code** qua transcript JSONL cục bộ, bỏ lịch sử cũ, không cần hook. Nhận diện đọc, tìm, sửa, chạy lệnh, chạy test (thành công/lỗi), lỗi công cụ, xong lượt.
- **4 công tắc**: Tiến độ, Lỗi, Từng thao tác, Xong lượt (mặc định bật Tiến độ + Lỗi, tối đa 1 tin tiến độ/phút). Gom tin, bỏ tin cũ, chống phát trùng.
- **Overlay Tắc Kè** nổi trên cửa sổ, kéo thả, nhún khi nói, menu chuột phải.
- **Lời bình theo ngữ cảnh** ghép từ mở đầu + sự kiện + cà khịa, có số lượt đọc, tên tệp, số lần lỗi.
- **Giọng Việt offline** Supertonic 3 qua sherpa-onnx; `.exe` ~27 MiB + model 139 MiB tải một lần.
- **6 bài test** (`python -B -m unittest -v`).
- **Thử LLM local** (Gemma 3 270M Q4_0 / IQ2_XXS): lời lệch ngữ cảnh hoặc lặp nguyên ví dụ trong prompt. Câu soạn trước bám tình huống tốt hơn → chưa nhúng LLM. Demo: [Q4](audio/demo-local-llm/tac-ke-q4.wav) · [IQ2](audio/demo-local-llm/tac-ke-iq2.wav) · [soạn trước](audio/demo-local-llm/tac-ke-soan-truoc.wav).
