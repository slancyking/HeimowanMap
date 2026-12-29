# 迷宫联机发行版凭证

## 首次配置

在可信的 Windows 电脑上，从客户端仓库根目录执行以下命令。已有本地工具时可跳过第一行。

```powershell
cargo build --locked --release --bin maze-signer
$key = Join-Path $HOME 'heimowan-maze.key'
.\target\release\maze-signer.exe keygen $key
```

- 工具只在终端显示 `MAZE_VERIFYING_KEY=...`。将等号右边的 64 位十六进制**公钥**配置到迷宫服务端。以后可用 `maze-signer.exe public <文件路径>` 重新查看公钥。
- 新建的 `.key` 文件保存 32 字节 Ed25519 私钥种子，编码为 64 位十六进制。把文件内容原样保存为客户端 GitHub 仓库的 Actions Secret `MAZE_SIGNING_KEY`，不要附加变量名、引号或文件路径。已登录 GitHub CLI 时可在客户端仓库中执行 `Get-Content -Raw $key | gh secret set MAZE_SIGNING_KEY`。密钥文件应限制访问并单独加密备份。生成工具不会覆盖已有文件。
- `SERVER_ADDR` 填服务端 IPv4 地址。`UPDATE_SIGNING_KEY` 仍用于更新清单签名。两把私钥必须独立保管，不得复用。服务端只接收联机根公钥。
- 正式安装包需要新服务端。切换后旧客户端只能离线使用。建议先用独立测试密钥和临时服务做联调，再协调客户端与服务端的上线时间。

## 每次发布

Release 工作流先构建签发工具，再在独立步骤中读取根私钥。工具为本次构建随机生成一对 Ed25519 密钥，签发包含水蓝档案、Cargo 版本和构建公钥的凭证。后续打包步骤只接收遮蔽后的 `HEIMOWAN_MAZE_CREDENTIAL`，由 `packaging/release.ps1` 检查凭证与当前版本是否一致。根私钥不参与客户端编译。打包日志的 `Maze build public key` 可用于单独撤销这一次构建。

客户端通过 WSS 获取每次连接独立的随机挑战。它先提交凭证和挑战签名，收到 `auth_ok` 后才发地图。服务端拒绝授权时客户端停止本次连接的自动重试，玩家仍可离线使用。无需账号或机器码。

发行版凭证可以阻止直接编译源码的副本使用联机服务。公开 EXE 内的构建私钥可能被提取，签名只能证明对方持有该版本的凭证，无法验证运行中的程序完整性或玩家身份。构建密钥泄露时撤销相应构建并发布新包。若根私钥泄露，应更换根密钥、替换服务端公钥并重新签发客户端。

## 本机联调

双客户端和百人同步测试使用测试专用的签发密钥，均会完成挑战验证。测试服务必须仅监听回环地址，使用独立的空数据库和下列公开测试公钥。**严禁把这个公钥配置到线上。** 每项测试都应使用全新的测试库。

```text
MAZE_VERIFYING_KEY=8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c
```

在客户端仓库执行以下命令。假设测试服务使用端口 61001，变量中不加路径。无需配置正式版签发密钥或凭证。

```powershell
$env:HEIMOWAN_SYNC_TEST_URL = "ws://127.0.0.1:61001"
cargo test --locked -p cg-app online_two_clients -- --ignored --nocapture
# 重启测试服务，切换到另一份空数据库后再运行
cargo test --locked -p cg-app hundred_workers_follow_then_branch_out -- --ignored --nocapture
```
