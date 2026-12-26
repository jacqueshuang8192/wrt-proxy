# GitHub Actions 打包

[工作流源码](../.github/workflows/openwrt.yml)使用 GitHub 托管的 Ubuntu 24.04 运行器。打包机不需要接入家中路由器，不需要填写 SSH 密码、节点信息或订阅链接。工作流只申请仓库内容读取权限，不会自动发布到 GitHub Releases。

## 在仓库中运行

1. 如果拿到的是 `PhoneProxy-GitHub-1.1.0.zip`，请先解压。确认仓库根目录同时包含 `.github/workflows/openwrt.yml`、`Makefile`、`root/`、`tools/`、`package.json` 和 `package-lock.json`。macOS 在 Finder 中按 ⌘ + Shift + . 可显示隐藏文件。
2. 将**解压后的源码**提交到自己的 GitHub 仓库。请保留隐藏的 `.github` 目录。无需提交 `node_modules/`、`.work/` 或 `dist/`。工作流会重新生成这些构建产物。
3. 在 GitHub **Actions → Build OpenWrt packages** 里查看结果。推送到 `main`、`master`、推送 `v*` 标签或提交 PR 会触发构建。工作流文件进入默认分支后，也可点 **Run workflow** 手动运行。
4. 在运行摘要点击所需的 APK 或 IPK。每个文件以原格式单独上传。完整 Mac 离线包已经是 ZIP，解压后可使用安装脚本。校验请下载同次运行的 `SHA256SUMS`。
5. 在目标路由器上按 [安装说明](../README.md) 确认包管理器和 CPU。定制固件优先以实际命令和架构为准。完整版仅适用于 ARM64。

### 源码结构

```text
.github/workflows/openwrt.yml
Makefile
root/                        LuCI 页面、rpcd 后端和启动服务
src/                         浏览器端 YAML 导入逻辑
packaging/                   安装、卸载和架构检查脚本
tools/ci.py                  下载校验、ARM64 虚拟机和试安装
tools/build.py               APK、IPK 生成与版本信息
tools/release.py             离线 ZIP、源码 ZIP 和独立下载文件
tests/                       单元测试和网络实验
```

### 包与校验

| 文件标记 | 用途 |
|---|---|
| `-arm64-*.apk` | apk，含 Linux ARM64 Mihomo |
| `-arm64_*.ipk` | opkg，含 Linux ARM64 Mihomo |
| `-lite-*.apk` / `-lite_*.ipk` | 路由器已装可用的 Mihomo |
| `PhoneProxy-ZWRT-*.zip` | Mac 安装脚本、四个安装包、源码和文档 |
| `SHA256SUMS` | 上述五份独立下载的 SHA-256 |

GitHub 直接下载的包名带有 `arm64` 或 `lite`，便于区分。两个版本在包管理器中的名称相同，只需安装一个。离线 ZIP 里按子目录分开，使用 ZIP 内自己的校验清单。

在同一目录保存一份安装包和校验清单后，可以在 Mac 终端逐个验证。请按实际文件名修改命令。

```sh
grep '  luci-app-phoneproxy-arm64-1.1.0-r1.apk$' SHA256SUMS | shasum -a 256 -c -
```

包不含官方签名。若 LuCI 拒绝未签名的 APK，请核对来源和校验结果后仅对该本地文件使用 `apk add --allow-untrusted`。无需修改全局认证配置。

## 构建和验证流程

- Actions 固定到提交 SHA，前端依赖使用 `npm ci`。在安装包生成前运行测试和 ShellCheck。
- 下载官方 OpenWrt 25.12.7 和 24.10.8 的 ARM64 内核及根文件系统、Alpine 3.23.0 最小根文件系统、Mihomo v1.19.36。脚本逐个验证预先固定的 SHA-256。任何输入不匹配都会停止构建。
- 启动无公网出口的 QEMU ARM64 虚拟机。仅将 SSH 转发到运行器的回环地址，使用临时密钥。APK 使用隔离目录中的 apk-tools v3，IPK 按 OpenWrt 的三成员格式生成。打包过程不改动运行器的包管理器设置。
- 在虚拟机中试装，逐文件核对校验值。每种包均验证初始状态和卸载。完整版还会启用虚拟测试设备的规则，确认核心和保护表就绪后停用。虚拟机不向真实上游代理发送数据。
- 只有检查通过才会上传安装文件。项目使用 [upload-artifact 的单文件上传模式](https://github.com/actions/upload-artifact/blob/cf430e030ddbb5b0abf93d22962f4752f3646cd9/README.md#upload-an-individual-file-unzipped)。手动运行方法见 [GitHub 官方说明](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/manually-run-a-workflow)。

## 在 Linux 上复现

使用有 Python 3.10+、Node.js 24、curl、SSH 客户端、ShellCheck 和 `qemu-system-aarch64` 的环境。无需 KVM。以下命令在仓库根目录运行。

```sh
npm ci --ignore-scripts --no-audit --no-fund
npm run bundle
npm test
python3 -u tools/ci.py
python3 tools/release.py
(cd dist/downloads && sha256sum -c SHA256SUMS)
```

所有独立下载文件生成在 `dist/downloads/`，源码压缩包在 `dist/`。本地已有镜像时可用 `--cache` 指定缓存目录，每次仍校验摘要。更新版本时修改 `Makefile` 中的 `PKG_VERSION` 和 `PKG_RELEASE`，同步 npm 版本及文档。标签格式示例为 `v1.1.0`，与 `PKG_VERSION` 不一致会停止打包。
