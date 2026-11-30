# Ý Tưởng Ứng Dụng: "Quản Đốc" Theo Dõi AI Agent Bằng Giọng Nói Vui Nhộn

## 1. Tổng Quan & Mục Tiêu Cốt Lõi
* **Khái niệm:** Một ứng dụng chạy ngầm (background app) trên máy tính, chuyên theo dõi hoạt động của các AI agent đang làm việc (như Claude CLI, Cursor, AutoGen, CrewAI...) và báo cáo lại cho người dùng bằng giọng nói với phong cách hài hước, vui nhộn hoặc châm biếm.
* **Tiêu chí thiết kế bắt buộc:**
  * **Chạy độc lập:** Không can thiệp vào luồng xử lý chính của các agent.
  * **0 Token:** Hoàn toàn miễn phí vận hành, không làm tiêu tốn token hay context của người dùng.
  * **Siêu nhẹ & Cài đặt 1 bước:** Bộ cài đặt duy nhất dưới **30 - 50 MB**, người dùng tải về cài đặt như phần mềm thông thường mà không cần cài thêm Python, Ollama hay thư viện phụ trợ.

---

## 2. Kiến Trúc Kỹ Thuật (Siêu Nhẹ & 0 Token)

| Thành phần | Công nghệ đề xuất | Dung lượng & Tài nguyên | Vai trò |
| :--- | :--- | :--- | :--- |
| **Lõi ứng dụng (Core)** | **Tauri (Rust)** hoặc **Go / C#** | ~10 - 15 MB (RAM < 30MB) | Chạy ngầm ở khay hệ thống (System Tray), quản lý cấu hình và luồng xử lý. |
| **Thu thập dữ liệu (Watcher)** | File System Watcher + Regex | ~0 MB | Âm thầm đọc file log, lịch sử phiên làm việc hoặc theo dõi tiến trình hệ thống (`psutil`) mà agent xuất ra. |
| **Bộ não kịch bản (Template Engine)** | **Dynamic JSON Template** | ~1 MB | Lắp ghép câu thoại hài hước từ các mảnh ghép có sẵn kết hợp biến số trích xuất từ log (tên agent, tên file, số lần lỗi...). |
| **Giọng đọc (TTS)** | **Edge-TTS** (WebSocket) / **OS Native TTS** | 0 MB | Chuyển văn bản thành giọng nói tiếng Việt tự nhiên miễn phí qua dịch vụ của Microsoft Edge hoặc bộ đọc có sẵn trên Windows/macOS. |

---

## 3. Cơ Chế Tạo Lời Thoại Tự Nhiên (Không Cần AI Nặng)
Thay vì nhúng các mô hình AI cục bộ nặng hàng gigabyte vào bộ cài, ứng dụng sử dụng **Công thức lắp ghép động 3 phần** từ file dữ liệu JSON để tạo ra hàng nghìn tổ hợp câu nói không trùng lặp:

1. **Trích xuất biến số thực tế từ Log:** Dùng Regex bắt các thông tin đắt giá như `{agent_name}`, `{file_name}`, `{error_count}`, `{duration}`.
2. **Lắp ghép ngẫu nhiên (Mở đầu + Sự kiện + Bình luận):**
   * *Mở đầu:* `"Báo cáo sếp,"` / `"Ối giời ơi,"` / `"Tin nóng hổi đây,"`
   * *Sự kiện:* `"con {agent_name} vừa làm sập file {file_name} lần thứ {error_count} rồi."`
   * *Bình luận:* `"Chắc nó đang buồn ngủ đấy!"` / `"Kiểu này tối nay lại tăng ca nhé!"`
   * *Tính toán:* 20 câu mở đầu × 20 mẫu sự kiện × 20 câu bình luận = **8.000 câu thoại khác nhau** chỉ với vài KB dữ liệu.

---

## 4. Trải Nghiệm Người Dùng & Chống Làm Phiền
* **Cơ chế gom nhóm (Batching) & Lọc sự kiện:** Không đọc liên tục từng dòng log gây ồn ào. App chỉ lên tiếng theo chu kỳ (ví dụ: 2-3 phút/lần) hoặc kích hoạt ngay khi có sự kiện đáng chú ý (hoàn thành tác vụ, gặp lỗi lặp lại, bị kẹt vòng lặp).
* **Tùy chọn mở rộng (Optional Power-User Mode):** Mặc định chạy chế độ siêu nhẹ (0 token). Tuy nhiên, trong phần Cài đặt (Settings) vẫn chừa sẵn ô nhập API Key (Gemini/OpenAI) hoặc địa chỉ Ollama local dành cho những người dùng muốn tự mở khóa chế độ "AI bình luận tự do".

---

## 5. Roadmap: Đã làm và bước tiếp theo

Các mục 1–4 ghi lại ý tưởng ban đầu. Bản hiện tại là [Agent Snitch Live cho Windows](dist/AgentSnitch-Live.exe), chạy trực tiếp từ một file `.exe`.

### Các mốc đã hoàn thành

| Mốc | Kết quả |
| :--- | :--- |
| **MVP theo dõi Claude Code** | Đọc phần mới của transcript JSONL cục bộ khi Claude đang chạy, bỏ qua lịch sử trước lúc mở app. Không cần hook hay sửa cấu hình Claude. Nhận diện đọc, tìm, sửa tệp, chạy lệnh, lỗi công cụ và xong lượt trả lời. |
| **Kiểm soát mức độ nói** | Có bốn công tắc riêng: **Tiến độ**, **Lỗi**, **Từng thao tác**, **Xong lượt**. Mặc định chỉ bật Tiến độ và Lỗi, với tối đa một tin tiến độ mỗi phút khi có hoạt động mới. App gom tin, bỏ tin cũ và tránh đọc hai lần cùng một thao tác khi bật cả Tiến độ và Từng thao tác. |
| **Tắc Kè Mách Lẻo** | Từ bản console, qua bản icon khay hệ thống, đến nhân vật toàn thân phủ lên cửa sổ Windows. Overlay trong suốt, kéo thả được và nhún nhẹ khi nói. Bấm phải vào bé để nghe thử, bật/tắt từng loại tin hoặc thoát. |
| **Bình luận theo ngữ cảnh** | Ghép lời từ hoạt động quan sát được: số lượt đọc, tên tệp vừa sửa, lần báo lỗi trong đợt hiện tại và diễn biến kiểm thử. Phân biệt bắt đầu chạy test, lệnh test báo lỗi và lệnh test kết thúc không báo lỗi. Thay đổi câu mở đầu và lời cà khịa giữa các tin. |
| **Giọng Việt tổng hợp lúc chạy** | Bản thử từng dùng 12 rồi 19 clip thu sẵn. Bản Live chuyển sang **Supertonic 3** qua `sherpa-onnx`: tạo giọng Việt cục bộ từ lời vừa soạn, không gửi transcript ra ngoài, không API key hay token LLM. Bản `.exe` khoảng **27 MiB**; model tải một lần khoảng **139 MiB** và được dùng offline sau đó. |

### Đã kiểm chứng

- Bộ đọc nhận diện đủ bốn loại tin trên transcript Claude Code thật. Bản Live đã tổng hợp hai câu khác nhau từ sự kiện tiến độ và lỗi trong thử nghiệm bằng transcript mô phỏng khi chặn truy cập mạng.
- Overlay đã được kiểm tra trên Windows: nổi trên cửa sổ, nền trong suốt cho phép bấm xuyên qua, kéo thả và thao tác qua menu chuột phải. Bản `.exe` Live đã chạy thử phát giọng offline.
- `python -B -m unittest -v`: **6 bài kiểm thử** cho việc bỏ lịch sử cũ, đọc bản ghi chưa hoàn chỉnh, nhận diện kết quả test, gom tiến độ, tắt tin đang chờ và tránh phát trùng.

### Thử nghiệm lời bình bằng LLM local

Hai bản **Gemma 3 270M Instruct** chạy bằng `llama.cpp` trên CPU. Cả ba clip dùng cùng ba bản tin mô phỏng và cùng giọng Việt Supertonic 3; chỉ thay câu bình cuối bản tin.

| Phương án | Kết quả nghe thử |
| :--- | :--- |
| [Gemma Q4_0 · 242 MB](audio/demo-local-llm/tac-ke-q4.wav) | Có thay đổi câu giữa các tin, nhưng thường lệch ngữ cảnh. Ví dụ, sau tin lệnh test chạy lại không báo lỗi, model nói “Em muốn sếp!”. |
| [Gemma UD-IQ2_XXS · 180 MB](audio/demo-local-llm/tac-ke-iq2.wav) | Cả ba tình huống đều lặp nguyên câu “Em tranh thủ đi pha trà nha sếp!” từ ví dụ trong prompt. |
| [Câu soạn trước · không cần LLM](audio/demo-local-llm/tac-ke-soan-truoc.wav) | Bám sát từng tình huống hơn trong lần thử này. Ví dụ, sau hai lần test báo lỗi: “Khoan dọn tiệc, em còn nghe mùi khét.” |

**Quyết định hiện tại:** Chưa nhúng LLM local. Ưu tiên câu bình soạn theo diễn biến và chỉ phát khi có tin đáng kể để giảm lặp ý, giữ app nhẹ và không tốn token API. Kết quả mới dựa trên ba tình huống; các con số trên là dung lượng file model. Chưa đo RAM hay độ trễ trên máy yếu.

### Tiếp theo

1. **Thử trên các phiên Claude CLI dài.** Đo thời gian từ lúc Claude ghi sự kiện đến lúc bé lên tiếng; đo RAM/CPU khi chờ và khi tổng hợp giọng. Chưa xác nhận mục tiêu RAM dưới 30 MB.
2. **Tinh chỉnh cách kể từ phản hồi thực tế.** Gom các sự kiện liên quan thành một bản tin (ví dụ: test lỗi → sửa tệp → chạy lại), chỉ thêm câu cà khịa khi hợp tình huống và giữ im khi không có diễn biến mới đáng kể. “Xong lượt” chỉ có nghĩa Claude đã trả lời xong; thiếu hoạt động chưa đủ để kết luận agent bị treo.
3. **Mở rộng tích hợp sau khi bản Claude CLI ổn định.** Cursor, Windsurf, các framework agent khác và bản macOS chưa được triển khai.
