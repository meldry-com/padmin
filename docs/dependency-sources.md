# Cargo 依赖来源与更新

Padmin 从 crates.io 获取 Glory 0.14.0。Sapid 0.13.x 依赖 Glory 0.13，因此暂时锁定 Sapid 上游适配 Glory 0.14 的提交 7cbfb19。构建需要 Rust 1.99 或更高版本。应用保留 Glory 的 `web` 和 `ssr` 功能，Sapid 与应用共用同一份 Glory。

## 清单与锁

`Cargo.toml` 声明版本范围或 Git 提交，`Cargo.lock` 记录具体版本、来源和校验和。默认构建和 CI 使用同一份锁文件，由 Cargo 获取依赖。

Sapid 0.14.0 发布到 crates.io 后，将清单中的 Sapid 依赖改回版本号。更新时运行 `cargo update -p glory -p sapid`，检查锁文件，再运行 `cargo check --locked --target wasm32-unknown-unknown` 和 `cargo test --locked`。

## 构建入口

`python scripts/glory.py` 的 check、test、build 命令均使用仓库的 Cargo 清单和 `--locked`。源码摘要覆盖应用、构建脚本、清单和锁文件。构建前后的摘要必须一致。

CI 先运行完整 cargo metadata --locked，随后执行同一构建入口。依赖由 Cargo 获取至配置好的缓存，不再额外 checkout Glory/Sapid。Docker 只打包已生成的 dist 静态产物，保留运行配置冒烟、双架构、GHCR 和可选 Docker Hub 发布。

## 失败根因与历史验证

旧提交 9967cc7 的 Cargo 更新任务 40222575838、40222575889、40222570698 在文件读取阶段找不到仓库外 Glory/Sapid path；这不是 Rust 编译失败或外部服务故障。

过渡提交 1136a7c 的独立 Git 清单修复已在远端证明可行：Cargo 扫描 40224332753、npm 40224332965、GitHub Actions 40224333005 及 futures/serde_json/serde-saphyr 的三个重算任务均成功；Docker 40224325287 的 smoke-test、双架构构建和镜像发布均成功。该提交曾使用本地镜像构建入口，现已按统一 Git main 约束删除，不能将其旧证据冒充最终入口的远端验收。历史日志保留在 D:/BuildCache/padmin-ci-20261026/remote-1136a7c/。

当前 Git main 方案的本地复验证据位于 D:/BuildCache/padmin-ci-git-main-20261026/。后续远端验收需绑定本轮新提交 SHA。没有在本机执行 Docker 构建，也未修改共享 Glory/Sapid 工作树。

本轮 Git main 默认入口的本地结果：完整 locked metadata、native all-targets/wasm32 check、25 项 Rust 单测、release 和真实 Edge 冒烟均通过；冒烟核对实际 HTTP WASM、fixture PKCE、用户创建页及中文资源，临时浏览器/服务已退出。source-verification.json 确认单一 Glory/Sapid、没有 path 依赖或外部工作树摘要输入，且构建前后仓库锁不变。YAML/Python 与补丁空白检查亦通过。源码 SHA256：64755b59f3010cae7a3271aadcb31d63e20bdd52015cecbc334483ec9858513a；WASM SHA256：35bb19ac27ed20270e9e88b56da04e9cb11299660766d34ff2cab7166b10b251。
