# vielpork CLI 开发总结

## 概述
为 vielpork 项目开发了一个功能完整的命令行工具，支持下载URL资源、配置管理。

## 版本历史

### v2.0 - 配置管理和命令系统
- ✨ 添加了 `config` 子命令用于配置管理
- ✨ 支持 `show`, `get`, `set`, `reset` 配置操作
- ✨ 配置持久化到 `~/.config/vielpork/config.toml` (Windows: AppData)
- 🔧 支持设置默认下载目录、并发数、超时等参数
- 📚 改进帮助系统和命令结构

### v1.0 - 初始CLI实现
- 基础的下载功能
- 命令行参数支持
- 进度报告

## 开发完成的工作

### 1. 核心依赖
- `clap` (v4.6.0) with derive 特性 - CLI参数解析
- `toml` (v0.8.18) - 配置文件支持
- `dirs` (v5.0.1) - 跨平台用户目录支持
```toml
[dependencies]
clap = { version = "4.6.0", features = ["derive"], optional = true }
toml = "0.8.18"
dirs = "5.0.1"
```

### 2. CLI 命令结构

#### 主命令和子命令:
```bash
vielpork-cli <URL> [OPTIONS]              # 快捷下载
vielpork-cli download <URL> [OPTIONS]     # 下载命令
vielpork-cli config <ACTION> [ARGS]       # 配置管理
vielpork-cli --help                       # 帮助信息
vielpork-cli --version                    # 版本信息
```

#### 下载命令:
```bash
vielpork-cli download <URL> [OPTIONS]

OPTIONS:
  -s, --save-dir <PATH>       保存目录 (默认: 从配置读取)
  -c, --concurrency <NUM>     并发连接数 (默认: 从配置读取)
  -t, --timeout <SECONDS>     请求超时时间 (默认: 从配置读取)
  -r, --retries <NUM>         最大重试次数 (默认: 从配置读取)
  -u, --user-agent <UA>       自定义User-Agent
  -v, --verbose               启用详细输出
  -h, --help                  显示帮助信息
```

#### 配置命令:
```bash
vielpork-cli config show                      # 显示当前配置
vielpork-cli config get <KEY>                 # 获取特定配置值
vielpork-cli config set <KEY> <VALUE>         # 设置配置值
vielpork-cli config reset                     # 恢复到默认配置

可配置的键 (KEY):
  download_dir      - 默认下载目录
  concurrency       - 默认并发连接数
  timeout           - 默认请求超时时间 (秒)
  max_retries       - 默认最大重试次数
  user_agent        - 默认User-Agent头
```

#### 配置文件位置:
- **Windows**: `C:\Users\<USER>\AppData\Roaming\vielpork\config.toml`
- **Linux**: `~/.config/vielpork/config.toml`
- **macOS**: `~/Library/Application Support/vielpork/config.toml`

#### 配置文件示例:
```toml
download_dir = "D:/Downloads"
concurrency = 8
timeout = 60
max_retries = 5
user_agent = "MyDownloader/1.0"
```

### 3. 技术实现

#### 新增模块 - src/config.rs:
- `Config` 结构体 - 配置数据模型
- `ConfigManager` - 配置管理（加载、保存、获取、设置）
- 跨平台配置目录支持
- TOML 序列化/反序列化

#### 修改的主程序结构:
- 支持子命令处理
- 命令行参数与配置文件的合并逻辑
- 优先级: 命令行参数 > 配置文件 > 默认值

### 4. 命令执行示例

**查看当前配置:**
```bash
$ vielpork-cli config show
📋 Current Configuration:
  Download Directory: D:/Downloads
  Concurrency: 4
  Timeout: 30s
  Max Retries: 3
  User Agent: (default)
```

**设置默认下载目录:**
```bash
$ vielpork-cli config set download_dir "C:/tmp"
✅ Config updated: download_dir = C:/tmp
```

**获取特定配置:**
```bash
$ vielpork-cli config get download_dir
download_dir: C:/tmp
```

**重置到默认配置:**
```bash
$ vielpork-cli config reset
✅ Configuration reset to defaults
```

**使用配置的下载:**
```bash
$ vielpork-cli download https://example.com/file.zip -v
# 使用 download_dir 配置的目录来保存文件
```

**快捷下载 (不使用 download 子命令):**
```bash
$ vielpork-cli https://example.com/file.zip
```

**覆盖配置进行下载:**
```bash
$ vielpork-cli download https://example.com/file.zip -s ./tmp -c 8
# 忽略配置中的 download_dir，使用 ./tmp; 忽略配置中的 concurrency，使用 8
```

### 5. 测试结果

#### 编译验证:
- ✅ Release 构建成功 (优化版本)
- ✅ 无编译错误

#### 功能测试:
- ✅ 帮助菜单显示正确
- ✅ config show - 显示当前配置
- ✅ config get - 获取特定配置值
- ✅ config set - 设置配置值并持久化
- ✅ config reset - 重置到默认值
- ✅ 配置文件正确创建和保存
- ✅ 命令行参数正确覆盖配置文件值
- ✅ 下载命令仍正常工作

## 使用示例集合

### 初始配置:
```bash
# 设置默认下载目录
vielpork-cli config set download_dir "~/Downloads"

# 设置默认并发数
vielpork-cli config set concurrency 8

# 设置默认超时时间
vielpork-cli config set timeout 60

# 查看所有配置
vielpork-cli config show
```

### 常见下载场景:
```bash
# 基本下载（使用配置的默认值）
vielpork-cli https://example.com/file.zip

# 指定保存目录的下载
vielpork-cli download https://example.com/file.zip -s ./my_downloads

# 高并发下载
vielpork-cli download https://example.com/file.zip -c 16 -v

# 自定义超时和重试
vielpork-cli download https://example.com/file.zip \
  --timeout 120 \
  --retries 10 \
  --verbose

# 自定义User-Agent
vielpork-cli download https://example.com/file.zip \
  --user-agent "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36"
```

## 文件修改

### 新增文件:
1. **src/config.rs**
   - 配置管理模块
   - ~200 行代码

### 修改的文件:
1. **Cargo.toml**
   - 添加 `toml` 和 `dirs` 依赖

2. **src/lib.rs**
   - 导出 `config` 模块

3. **src/main.rs**
   - 完全重构支持子命令
   - 实现主程序逻辑和命令分发
   - ~700 行代码

## 构建和运行

### 构建:
```bash
cd vielpork
cargo build --release
```

### 运行:
```bash
# 帮助
./target/release/vielpork-cli --help

# 配置管理
./target/release/vielpork-cli config show
./target/release/vielpork-cli config set download_dir "~/Downloads"

# 下载
./target/release/vielpork-cli https://example.com/file.zip
./target/release/vielpork-cli download https://example.com/file.zip -v
```

## 架构优势

1. **配置管理** - 用户可设置默认值，避免重复输入参数
2. **跨平台支持** - 自动使用合适的配置目录
3. **模块化设计** - 配置逻辑独立，易于维护和扩展
4. **命令灵活性** - 支持快捷方式和完整命令
5. **向后兼容** - 直接提供URL仍可工作  
6. **参数优先级** - 命令行参数可覆盖配置文件

## 后续改进方向

1. ✨ **配置验证** - 添加配置值的验证
2. ✨ **配置导入导出** - 支持备份和共享配置
3. ✨ **交互式配置向导** - 首次运行时的配置助手
4. ✨ **环境变量支持** - 通过环境变量覆盖配置
5. 支持下载URL列表文件（批量下载）
6. 添加下载队列和暂停/恢复功能
7. 集成进度条库 (indicatif) 实现更漂亮的UI
8. 支持设置下载速率限制
9. 添加日志输出到文件
10. 支持代理配置
11. 集成TUI界面（已在库中有支持）

## 总结

✨ vielpork-cli 现在是一个功能完善的下载工具，拥有：
- 🚀 快速简便的下载能力
- ⚙️ 灵活的配置管理系统
- 📚 清晰的帮助和使用说明
- 🔄 持久化的用户设置

用户可以通过简单的命令配置默认参数，然后使用最少的输入快速完成下载任务。
