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

## 兼容范围

跨品牌支持取决于设备向 Windows 提供的接口。罗技（Logitech）、雷蛇（Razer）、雷柏（Rapoo）等品牌的键鼠可按下表检查通用识别条件。读取 2.4G 电量或改写板载设置时，还要看具体型号、固件和接收器。

| 设备与连接方式 | PeriLink 可用功能 |
| --- | --- |
| USB 键盘和鼠标 | 通过标准 HID 键鼠接口识别设备。设备若提供标准 HID Battery Strength 电量报告，可显示剩余电量。 |
| 蓝牙外设 | 可识别已配对的部分鼠标、键盘、音频设备、手柄和手表。电量来自 Windows 可读取的设备属性，部分蓝牙低功耗设备也可从标准电池服务读取。手柄能显示连接状态时，电量仍取决于系统是否能读到。 |
| 2.4G 接收器 | 按接收器上报的设备接口识别。通用键鼠接口可用于识别设备，带专用协议的型号适配见下表。 |
| USB、蓝牙和有线音频 | 可使用 Windows 中已启用的播放和录音设备，包括 3.5 mm 耳机、USB 声卡、蓝牙音响和显示器音频。支持输出音量、麦克风静音和托盘应用混音。模拟有线设备会使用系统声卡名称。 |
| 支持 Windows 动态灯光的 USB 键盘 | 在设备能与 Windows 灯光接口匹配，且系统允许应用控制时，可设置整体颜色。 |

### 已接入的专用协议

| 品牌 | 设备与连接 | 已实现的功能 |
| --- | --- | --- |
| 华硕 ROG | 部分 2.4G 鼠标，通过支持的 OMNI 接收器连接 | 电量和充电状态。支持写入的型号可调 DPI 档位、回报率、直线修正、传感器角度和按键映射。 |
| 华硕 ROG | 部分 USB 或 2.4G 键盘 | 电量和板载配置读取。支持写入的型号可调灯效、亮度、速度、按键映射及去抖时间。 |
| LunaFury | 部分 USB 或 2.4G 鼠标 | 读取电量和充电状态。 |
| 江湾 Everglide | 部分 USB 磁轴键盘 | 灯光及键位层、逐键触发行程、快速触发（RT）、上下死区和多键实时行程。 |
| 盖世小鸡 GameSir | 部分 USB 手柄 | 读取设备报告的电量或充电状态。蓝牙模式的显示范围见上表。 |

### 外设控制

- 按键映射可用实体键盘录入，也可在虚拟键盘上点选。「放大编辑」会扩大可移动的编辑窗口，退出后恢复原大小和位置。
- 磁轴参数可用滑杆、数值输入和快捷预设调整。「应用到键盘」会写入并读回当前板载配置。实时行程检测只在性能页前台运行，也可以手动暂停。
- 音量和麦克风设置通过 Windows 的音频接口生效。应用的设备偏好支持跟随系统默认，部分应用在下次播放或通话时切换。

反馈兼容性时，请提供品牌、型号、连接方式和希望使用的功能。序列号、蓝牙地址和个人设备截图可以省略。

## 本地构建

使用 Windows 上的 Rust 工具链即可构建便携版。

```powershell
cargo build --manifest-path native/Cargo.toml --release --locked --bin PeriLink
```

生成文件位于 `native/target/release/PeriLink.exe`。把新版放到原目录即可继续使用原配置。便携版的配置与电量历史保存在可执行文件旁的 `LinkScope.ui`、`LinkScope.refresh`、`LinkScope.links`、`LinkScope.readings` 和 `LinkScope.curves`。

品牌素材用于标识设备。来源包括 [Simple Icons](https://github.com/simple-icons/simple-icons)、[LunaFury](https://www.lunafury.games/)、[Sony 字标](https://commons.wikimedia.org/wiki/File:Sony_logo.svg)、[ATK](https://www.atk.store/)、[VGN](https://vgnlab.com/)、[MCHOSE](https://www.mchose.store/)、[雷柏](https://www.rapoo.com/)、[GameSir](https://gamesir.com/) 和 [Everglide 官网图标](http://www.everglide.com.cn/favicon.ico)。
