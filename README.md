# NavTune

Ứng dụng chỉnh âm thanh toàn hệ thống cho macOS, thuộc hệ sinh thái [navtools.vn](https://navtools.vn). Miễn phí.

NavTune nhận toàn bộ âm thanh của máy (YouTube, Chrome, Safari, Spotify…), chỉnh EQ và hiệu ứng, rồi phát ra tai nghe / loa đang dùng, kể cả Bluetooth. Không cài driver, không cần quyền quản trị.

**Bản Windows** nằm ở nhánh [`windows`](https://github.com/anhvan17396/NavTune/tree/windows): cùng bộ xử lý âm thanh, cùng preset và cùng định dạng file preset.

## Mới trong v1.7: viết lại bằng Rust

Toàn bộ app được viết lại bằng Rust theo bản Windows 1.7.0, không còn Swift. Lần đầu mở, app tự lấy cài đặt, preset riêng và danh sách ứng dụng đã tắt tiếng từ bản 1.3.

- **Giao diện mới** vẽ bằng GPU, 5 phong cách: Theo macOS, Kính tối, Kính sáng, Cyber Neon, OLED Tối giản
- **Đang phát**: tên bài, ca sĩ, ảnh bìa và nút phát / dừng / chuyển bài cho Spotify, Music, YouTube trên trình duyệt…
- **Màn hình nhỏ** luôn nổi trên cùng: đĩa than xoay, ảnh bìa hoặc video trực tiếp của cửa sổ đang phát, 8 kiểu sóng nhạc, dạng ngang hoặc dọc
- **Hiệu ứng mới**: Giọng hát nổi bật, Độ ấm Analog, và nút Âm thanh Studio bật nhanh cả bộ
- **Âm lượng riêng từng ứng dụng** từ 0 đến 200%, kể cả khi ứng dụng đó vẫn dùng EQ chung
- **Độ trễ xử lý** ba mức: Thấp, Cân bằng, An toàn
- **Tự chọn preset theo nội dung** dùng YAMNet, chạy ngay trên máy, cùng cách chọn với bản Windows
- Sửa lỗi: đổi thiết bị đúng lúc preset đang chuyển không còn lưu lại đường EQ dở dang

## Tính năng

**Bộ chỉnh âm**
- EQ 10 băng (32 Hz – 16 kHz), ±12 dB, kèm biểu đồ phổ thời gian thực và đường đáp tuyến
- EQ tham số tối đa 10 băng, kéo điểm ngay trên biểu đồ, 5 kiểu lọc: Peak, Low shelf, High shelf, Low cut, High cut
- 24 preset theo dòng nhạc; preset riêng lưu, đổi tên, xoá, nhập / xuất file JSON
- Bass, Độ trong, Giọng hát, Độ ấm, Không gian 3D, Cân bằng âm lượng, Tăng âm lượng; bộ limiter chống vỡ tiếng luôn bật
- Nghe bản gốc để so sánh (⌘B)

**Từng ứng dụng**
- Dùng EQ chung, một preset riêng, hoặc giữ nguyên âm thanh gốc
- **Tắt tiếng ở loa** mà ứng dụng vẫn phát bình thường: OBS vẫn livestream đủ tiếng, phần mềm ghi màn hình vẫn thu được. macOS chặn tiếng tới **mọi** thiết bị phát, nên ứng dụng phát vào thiết bị ảo (BlackHole, Loopback…) cũng bị chặn ở đó
- Tắt NavTune hoặc thoát app thì mọi ứng dụng có tiếng lại; nếu app bị buộc thoát, macOS tự gỡ

**Thiết bị**
- Chọn thiết bị phát hoặc theo mặc định của macOS
- Nhớ cài đặt riêng cho từng thiết bị, tự đổi khi kết nối tai nghe / loa Bluetooth
- Tự khởi động lại khi mất tín hiệu, khi thiết bị đổi tần số lấy mẫu, khi máy thức dậy
- Không có gì phát trong 10 giây thì vào chế độ chờ, có tiếng là chạy lại ngay

**Tiện ích**
- Bảng chỉnh nhanh ở thanh menu, chuột phải để mở menu
- Tiếng Việt / English, khởi động cùng máy, hiện / ẩn trên Dock

## Cài đặt và quyền

Cần macOS 15 trở lên. Lần đầu mở, bấm **Bắt đầu sử dụng**. macOS sẽ hỏi quyền **ghi âm thanh hệ thống**, bấm **Cho phép**. NavTune chờ đến khi được trả lời; trong lúc đó âm thanh vẫn phát như chưa chỉnh.

| Quyền | Khi nào cần |
|---|---|
| Ghi âm thanh hệ thống | Bắt buộc, để nhận được âm thanh của các ứng dụng |
| Ghi màn hình | Chỉ khi chọn **Video trực tiếp** ở màn hình nhỏ. Bật xong phải mở lại app |

Đã lỡ từ chối: Cài đặt hệ thống → Quyền riêng tư & Bảo mật → Ghi màn hình & âm thanh hệ thống → bật NavTune.

Âm thanh chỉ được xử lý trên máy, không ghi lại và không gửi đi đâu.

## Cần biết

- **Đang livestream cả màn hình**: màn hình nhỏ tự hiện khi có nhạc và sẽ lọt vào luồng phát. Tắt ở *Cài đặt → Tự hiện màn hình nhỏ khi Spotify, YouTube… phát nhạc*.
- Tên bài và ảnh bìa lấy qua một API riêng của Apple. Nếu Apple thay đổi API này, chỉ phần Đang phát biến mất, âm thanh không bị ảnh hưởng.
- Giao diện tự vẽ nên chưa dùng được với VoiceOver.
- Cài đặt nằm ở `~/Library/Application Support/NavTune/settings.json`, nhật ký ở `~/Library/Logs/NavTune/navtune.log`.

## Build, chạy và đóng gói

Cần [Rust](https://rustup.rs) 1.88 trở lên và Command Line Tools của Xcode (`xcode-select --install`). Nếu Terminal báo không có lệnh `cargo`, chạy `. "$HOME/.cargo/env"` trước.

```sh
./scripts/build_app.sh               # tạo build/NavTune.app
./scripts/build_app.sh build/new     # tạo vào thư mục khác, khi NavTune đang chạy từ build/
open build/NavTune.app
cargo test --workspace               # kiểm tra bộ xử lý âm thanh, nhận dạng nội dung, cài đặt, giao diện
./scripts/make_dmg.sh                # tạo build/NavTune-<phiên bản>.dmg
./scripts/make_icon.sh               # vẽ lại Resources/AppIcon.icns sau khi đổi logo
```

Script build không ghi đè app đang chạy, vì làm vậy macOS sẽ coi app là đã bị thay đổi và có thể thu lại quyền.

Dùng khi phát triển, không đụng tới thiết bị âm thanh:

```sh
cargo run -- --preview                                       # mở app với dữ liệu mẫu
cargo run -- --screenshots <thư mục> [vi|en] [dark|light|neon|minimal]
```

Đặt biến `NAVTUNE_DATA=<thư mục>` để app dùng cài đặt ở thư mục khác.

Kiểm tra đường phát trên một thiết bị thật (chỉ phát im lặng, không cần cấp quyền):

```sh
NAVTUNE_TEST_DEVICE=<UID thiết bị> cargo test -p navtune-core --lib -- --ignored
```

Số phiên bản nằm ở `Cargo.toml`; script build tự ghi vào app.

## Hiệu năng

Đo trên Mac mini M4, macOS 27, bản release:

| Tình huống | Kết quả |
|---|---|
| Không mở cửa sổ, chưa xử lý âm thanh | 0% CPU, ~14 MB RAM |
| Một cửa sổ đang chuyển động (30 hình/giây) | ~4% một nhân |
| Cửa sổ chính và màn hình nhỏ cùng lúc | ~6,4% một nhân |
| Riêng bộ xử lý âm thanh, EQ 10 băng | 0,27% một nhân |
| Riêng bộ xử lý âm thanh, EQ và mọi hiệu ứng | 0,45% một nhân |

Cửa sổ bị che hoặc đóng thì ngừng vẽ hoàn toàn.

## Phát hành công khai

Bản build mặc định chỉ ký tạm (ad-hoc), chạy tốt trên máy này. Máy khác sẽ bị Gatekeeper cảnh báo. Mỗi lần build lại, chữ ký ad-hoc đổi nên macOS hỏi lại quyền ghi âm thanh hệ thống. Ký bằng Developer ID thì quyền được giữ qua các bản cập nhật:

1. Đăng ký Apple Developer Program (99 USD/năm), tạo chứng chỉ **Developer ID Application**.
2. Build và ký:
   ```sh
   export SIGN_IDENTITY="Developer ID Application: <Tên> (<TEAMID>)"
   ./scripts/build_app.sh && ./scripts/make_dmg.sh
   ```
3. Notarize:
   ```sh
   xcrun notarytool submit build/NavTune-1.7.0.dmg --keychain-profile <profile> --wait
   xcrun stapler staple build/NavTune-1.7.0.dmg
   ```

App chỉ được build cho loại chip của máy đang build (Apple Silicon hoặc Intel).

## Cấu trúc mã

`crates/navtune-core`: âm thanh và dữ liệu, không có giao diện.

| File | Vai trò |
|---|---|
| `audio/tap_chain.rs` | Một chuỗi xử lý: process tap (Core Audio) + bộ xử lý + aggregate device phát ra thiết bị |
| `audio/mute_tap.rs` | Tắt tiếng ứng dụng ở loa mà không ảnh hưởng ứng dụng, livestream, ghi hình |
| `audio/router.rs` | Chia âm thanh: chuỗi chính cho EQ chung, mỗi ứng dụng cần âm thanh riêng một chuỗi |
| `audio/engine.rs` | Bật / tắt, chế độ chờ, phát hiện mất tín hiệu |
| `audio/processes.rs`, `activity.rs` | Tiến trình nào dùng âm thanh, thuộc ứng dụng nào (Chrome Helper → Chrome), đang phát hay không |
| `audio/processor.rs`, `biquad.rs`, `spectrum.rs` | Bộ xử lý thời gian thực, bộ lọc, phổ; chung với bản Windows |
| `audio/detector.rs`, `yamnet.rs`, `resampler.rs` | Nhận dạng nội dung để tự chọn preset; chung với bản Windows |
| `audio/media.rs`, `now_playing.js` | Bài đang phát và nút điều khiển |
| `audio/hal.rs`, `devices.rs` | Lớp mỏng trên Core Audio, danh sách thiết bị |
| `model/` | Cài đặt, preset, quy tắc từng ứng dụng, song ngữ; `legacy.rs` đọc cài đặt của bản 1.0–1.3 |

`crates/navtune-app`: ứng dụng.

| Thư mục | Vai trò |
|---|---|
| `state/` | App đang làm gì và nhớ gì; không vẽ, không mở cửa sổ |
| `ui/` | Các trang, bảng ở thanh menu, màn hình nhỏ, biểu đồ, phong cách |
| `gfx/` | Bộ vẽ trên Metal, chữ bằng Core Text |
| `mac/` | Phần nói chuyện với AppKit: cửa sổ, thanh menu, hộp thoại, video trực tiếp (ScreenCaptureKit) |

## Giấy phép bên thứ ba

YAMNet (Google, Apache 2.0), tên các lớp âm thanh AudioSet (Google, CC BY 4.0) và các thư viện Rust (MIT). Chi tiết trong [`THIRD-PARTY-NOTICES.txt`](THIRD-PARTY-NOTICES.txt), đi kèm trong app.
