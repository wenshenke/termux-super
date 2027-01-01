---
name: apk-toolkit
description: APK 实操流程：信息解析、JADX/Apktool 反编译、包名克隆、对齐签名、已安装应用提取与报错定位。
---

# APK 分析与重打包实操指南

本手册覆盖在 Termux 环境下对 APK 做信息解析、源码反编译、资源/smali 解码、包名克隆、对齐签名、提取已安装应用的完整流程。所用外部工具：`jadx`、`apktool`、`aapt2`、`apksigner`、`keytool`、`7zz`/`7z`、`java`。只分析自己有权分析的 APK，遵守软件许可。

## 1. 先预检工具是否就绪

```bash
command -v jadx apktool aapt2 apksigner 7zz java
```

缺哪个装哪个（`pkg` 是统一入口）：

```bash
pkg install -y openjdk-21 jadx apktool aapt2 7zip
```

- Java 侧用 `openjdk-21`；`apktool` 依赖 JDK 与 `aapt2`。
- 如果源里没有 `apksigner`，可以用 `openjdk-21` 运行 apksig jar；先确认 `java` 可用。
- `unrar` 按需安装：`pkg install -y unrar`。

## 2. 信息解析（优先纯解析，先不反编译）

APK 本质是 zip 包，可以先看内部结构：

```bash
unzip -l app.apk
```

用 `aapt2` 提取清单信息（包名、版本、权限、ABI 等）：

```bash
aapt2 dump badging app.apk
```

重点关注：
- `package`（包名）、`versionCode`、`versionName`。
- `uses-permission` 权限列表。
- `lib/<abi>/` 下的原生库，判断支持哪些 CPU 架构。

纯解析路径不依赖外部工具即可读出包名、版本、权限、四大组件、原生库、签名块等概要；`aapt2` 只用于交叉校验。

## 3. 反编译看 Java 源码（JADX）

```bash
jadx -d <输出目录> app.apk
```

常用选项：

- `--show-res`：一并导出解码后的资源文件。
- `--show-sml`：保留 smali 输出。
- `--no-src`：只导出资源，不反编译源码。

工作区建议：临时反编译放在临时目录（`$TMPDIR/apk-work/<hash>/`）；如果是要继续修改的持久工程，放到 `$HOME/apk-work` 下，避免被系统清缓存清掉。

注意：
- 大 APK 反编译较慢，日志里出现 `done` / `saved` 才算完成。
- JADX 输出以阅读为主，少数混淆或复杂语法的类不一定能还原成可直接编译的 Java。

## 4. 解码资源与 smali（Apktool）

需要改资源、改清单、改 smali 时用 Apktool：

```bash
# 解码到工程目录
apktool d -f -o <工程目录> app.apk

# 修改完成后回编
apktool b <工程目录> -o out.apk
```

解码后典型内容：`AndroidManifest.xml`、`res/`、`smali/`、`assets/`、`META-INF/` 等。

## 5. 包名克隆

克隆一个独立包名时，在 Apktool 解码后的工程里改：

1. `AndroidManifest.xml` 里的 `package="旧包名"` 改成新包名。
2. 同步修改 `android:authorities` 等引用里出现的旧包名前缀（`旧包名.xxx` → `新包名.xxx`）。
3. 注意 smali 源码、资源里可能还有硬编码的旧包名，按需一并替换。

改完再按第 4 步回编。

## 6. 对齐、签名与校验

回编出来的 APK 必须对齐 + 签名才能安装。

### 6.1 zipalign 对齐

```bash
aapt2 zipalign -f 4 in.apk out.apk
```

### 6.2 生成签名密钥（keystore）

```bash
keytool -genkeypair -v \
  -keystore k.jks -alias app \
  -storepass <密码> -keypass <密码> \
  -dname "CN=app" -validity 10000 -keyalg RSA -keysize 2048
```

### 6.3 签名

```bash
apksigner sign \
  --ks k.jks --ks-key-alias app \
  --ks-pass pass:<密码> \
  --out signed.apk aligned.apk
```

### 6.4 校验签名

```bash
apksigner verify --print-certs signed.apk
```

要点：
- 未签名或签名不一致的 APK 无法安装，也无法覆盖安装同包名的旧版本。
- 覆盖安装要求新旧签名一致；换了签名就得先卸载旧包。
- 先对齐再签名，顺序不要反。

## 7. 提取已安装应用

先按包名找 APK 路径（包含 base 和 split 分包）：

```bash
pm list packages                # 列出所有已安装包
pm path <包名>                  # 列出该应用 base.apk 与 split APK 的磁盘路径
```

把 `pm path` 返回的所有 APK（base + `split_config.*.apk`）一起复制出来——split APK 必须成套导出，单独 base 装不上。

## 8. 报错定位

- 回编 / 编译报错时，在日志里按 `文件:行号` 定位，例如 `res/values/strings.xml:5`、`smali/com/xxx/A.smali:12`。
- 常见错误：
  - 资源缺失或资源名重复。
  - `minSdk` / 目标 Android 版本不匹配。
  - 签名错误：先按第 6 步对齐签名。
  - 硬编码了旧路径或旧包名。
- 看原始命令输出日志，优先处理第一条 ERROR。

## 9. 注意事项

- 持久工程放 `$HOME/apk-work`，不要放易被清理的缓存目录。
- 大 APK、多 ABI 包会占用不少空间，操作前留意剩余存储。
- 反编译产物仅限分析和学习使用，不要绕过授权或许可。
