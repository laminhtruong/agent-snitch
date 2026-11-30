from collections import Counter
from dataclasses import dataclass
import ntpath
import random
import re


@dataclass(frozen=True)
class Activity:
    action: str
    subject: str = ""
    session: str = ""


class Batch:
    def __init__(self, activity, now):
        self.counts = Counter()
        self.add(activity, now)

    def add(self, activity, now):
        self.latest = activity
        self.received = now
        self.counts[activity.action] += 1


def spoken_filename(path):
    if not isinstance(path, str):
        return ""
    name = ntpath.basename(path)
    if not name or len(name) > 48 or name.startswith("."):
        return ""
    name = name.replace(".", " chấm ").replace("_", " ").replace("-", " ")
    return " ".join(re.findall(r"[^\W_]+", name))


NUMBERS = ("không", "một", "hai", "ba", "bốn", "năm", "sáu", "bảy", "tám", "chín")
DEMO = "Ta đa! Tắc Kè lên sóng. Claude đọc ba tệp rồi chuyển sang chạy kiểm thử. Nín thở nào!"
OPENERS = ("Sếp ơi!", "Có tin mới!", "À há!", "Úi chà!", "Nói nhỏ sếp nghe nè!", "Em vừa hóng được!")
LINES = {
    "read": ("Claude vừa đọc {file}", "Nó vừa giở {file} ra xem"),
    "search": ("Claude đang lục mã nguồn", "Nó vừa mở cuộc truy tìm trong mã nguồn"),
    "edit": ("Claude bắt đầu sửa {file}", "Nó vừa xắn tay chỉnh {file}"),
    "shell": ("Claude vừa chạy một lệnh", "Nó vừa gọi công cụ dòng lệnh"),
    "test": ("Claude bắt đầu chạy kiểm thử", "Nó vừa đưa bài kiểm thử lên sàn"),
    "test-ok": ("Lệnh kiểm thử vừa chạy xong, không báo lỗi", "Claude chạy kiểm thử xong, lệnh không báo lỗi"),
    "test-error": ("Lệnh kiểm thử vừa báo lỗi", "Claude vừa vấp ở bước chạy kiểm thử"),
    "error": ("Một thao tác của Claude vừa báo lỗi", "Nó vừa đụng một lỗi công cụ"),
    "done": ("Claude vừa trả lời xong lượt này", "Claude chốt lời cho lượt này rồi"),
}
QUIPS = {
    "read": ("Thám tử đang vào vai!", "Coi bộ hồ sơ này có chuyện.", "Em để mắt tiếp nha."),
    "search": ("Ai giấu manh mối thì khai mau!", "Đội soi mã đã vào vị trí.", "Em nằm vùng tiếp đây."),
    "edit": ("Em trực hiện trường đây.", "Tay áo đã xắn, để xem sao!", "Có biến thì em mách ngay."),
    "shell": ("Phòng máy lại lạch cạch!", "Máy làm việc, em làm chứng.", "Em chưa rời hiện trường."),
    "test": ("Mời cả phòng nín thở!", "Giờ thi bắt đầu!", "Khoan mở tiệc, chờ kết quả đã."),
    "test-ok": ("Cho em thả lỏng cái đuôi!", "Thở ra được một nhịp rồi.", "Em xin một tràng vỗ tay nhỏ!"),
    "test-error": ("Khoan dọn tiệc, có biến!", "Bài kiểm thử chưa chịu hợp tác.", "Em xin cất pháo giấy."),
    "error": ("Có một cú vấp, em báo sếp!", "Để xem nó gỡ vụ này ra sao.", "Em ghi vào sổ hóng hớt."),
    "done": ("Tắc Kè xin nghỉ lấy hơi!", "Em hạ mic cho lượt này nha.", "Sếp rảnh thì ghé xem lời khai."),
}


class Commentator:
    def __init__(self):
        self.previous = {}

    def choose(self, options):
        choice = random.choice([option for option in options if option != self.previous.get(options)])
        self.previous[options] = choice
        return choice

    def describe(self, batch, category):
        activity = batch.latest
        action = activity.action
        sentence = self.choose(LINES[action]).format(file=f"tệp {activity.subject}".strip())
        reads = batch.counts["read"]
        if category == "progress" and reads >= 2:
            number = NUMBERS[reads] if reads < len(NUMBERS) else str(reads)
            if action in {"edit", "test", "test-ok"}:
                sentence = f"Đọc tệp {number} lượt rồi. {sentence}"
            elif action == "read":
                sentence = f"Claude vừa có {number} lượt đọc tệp"
                if activity.subject:
                    sentence += f", gần nhất là tệp {activity.subject}"
        elif category == "error" and batch.counts[action] >= 2:
            errors = batch.counts[action]
            number = NUMBERS[errors] if errors < len(NUMBERS) else str(errors)
            sentence = f"{sentence}. Cùng loại đó đã báo lỗi {number} lần trong đợt này"
        return f"{self.choose(OPENERS)} {sentence}. {self.choose(QUIPS[action])}"
