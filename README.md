# PeriLink

PeriLink 是一款用原生 Rust 编写的 Windows 外设管理工具。它把鼠标、键盘、耳机、音箱和手柄的电量集中到一个托盘面板，也能按应用调音量、静音和切换音频设备。支持的外设可在详情里调整 DPI、灯光、按键映射和磁轴触发行程。便携版双击即可运行，设置和电量记录保存在本机。

[下载 PeriLink.exe](https://github.com/Cherishia/PeriLink/releases/latest/download/PeriLink.exe) · [查看发布版本](https://github.com/Cherishia/PeriLink/releases) · [反馈兼容性](https://github.com/Cherishia/PeriLink/issues)

## 设备与托盘

- **主界面**显示连接方式、电量、充电状态和最近读数。可拖动排序或隐藏设备，卡片会随窗口大小调整。接入有线设备时，也可以单独查看它的设置。
- **托盘**单击图标打开快捷面板，双击进入主窗口。拖动设备行左侧的手柄可改变顺序，拖动标题栏可移动整个面板。两种位置都会保存。
- **托盘卡片设置**支持自动选择或手动勾选，显示数量可设为 1 到 8 台。手动模式只显示已选设备。设置和托盘共用设备顺序。
- **外观与更新**支持跟随系统主题、自定义颜色、水波等电量样式以及开机自启。打开「设置 → 更新」可检查 GitHub 新版，并在原位置更新和重启。
- **48 小时电量曲线**显示真实采样。悬停可查看该次记录的日期、时间和剩余电量，断档会留白。

## 托盘应用混音

在托盘展开耳机或音箱，点「应用混音」。已经创建音频会话的应用会出现在列表中，可单独调音量或静音。「设备」可以选择这个应用的输出和输入，也可以切回 Windows 默认。设备偏好保存在 Windows，有些应用会在下次开始播放或语音通话时切换。

列表和设备选择页有滑动过渡，省电模式下直接切换。关闭面板后停止刷新应用音频，电量继续按设置的间隔更新。

## 外设控制

| 设备 | 可用功能 |
| --- | --- |
| 耳机和音箱 | 调节设备输出音量和麦克风静音。托盘提供按应用混音。提供电量的设备另有电量页，展示当前百分比、最后读数和近 48 小时波动。 |
| 已适配的鼠标 | 查看电量和配置。部分型号支持编辑或切换 DPI 档位、回报率、直线修正及按键映射。 |
| Everglide 江湾 AE64 Pro | 通过 USB 调节灯光和键位层。「性能」页会在实体键对应的键帽上显示实时行程，支持多键同时查看。滑杆、数值输入和可保存的快捷预设可用于逐键调节触发行程、RT 和两端死区。 |
| ROG Azoth 夜魔 | 在支持的连接方式下查看电量，并调节已适配的灯光、按键映射和性能选项。 |
| 手柄和其他无线外设 | 从支持的蓝牙、HID 或 XInput 接口读取连接状态及可用电量。 |

电量和可调功能取决于设备型号、固件和当前连接方式。按键映射支持实体键盘录入和标准虚拟键盘点选。鼠标详情在宽窗口并排显示按键图和目标编辑器，窄窗口可滚动和切换键区。「放大编辑」会放大可移动窗口，再点「退出放大」即可恢复原来的大小和位置。

通用 USB 鼠标和键盘按 HID 设备类型识别。蓝牙 LE 外设还可按系统报告的设备类别识别，型号名称无需包含「鼠标」或「键盘」。电量来自支持的标准接口或已适配的设备协议。

AE64 Pro 的参数编辑会先保留为草稿。选择「应用到键盘」后，PeriLink 会写入当前板载配置并读回确认。实时检测只在性能页处于前台时进行，可随时暂停。星闪悦动写入板载触发行程后，切回 PeriLink 会自动重新读取。PeriLink 写入后，刷新网页驱动也可读回。

## 本地构建

使用 Windows 上的 Rust 工具链即可构建便携版。

```powershell
cargo build --manifest-path native/Cargo.toml --release --locked --bin PeriLink
```

生成文件位于 `native/target/release/PeriLink.exe`。把新版放到原目录即可继续使用原配置。便携版的配置与电量历史保存在可执行文件旁的 `LinkScope.ui`、`LinkScope.refresh`、`LinkScope.links`、`LinkScope.readings` 和 `LinkScope.curves`。

品牌素材用于标识设备。来源包括 [Simple Icons](https://github.com/simple-icons/simple-icons)、[LunaFury](https://www.lunafury.games/)、[Sony 字标](https://commons.wikimedia.org/wiki/File:Sony_logo.svg)、[ATK](https://www.atk.store/)、[VGN](https://vgnlab.com/)、[MCHOSE](https://www.mchose.store/)、[雷柏](https://www.rapoo.com/)、[GameSir](https://gamesir.com/) 和 [Everglide 官网图标](http://www.everglide.com.cn/favicon.ico)。
