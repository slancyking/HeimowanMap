# 系统语言识别

界面与游戏文字共用 `Settings.game_text_script`，启动时按下面的优先级确定初始语言：

1. 用户曾在设置中手动切换：固定使用该选择。
2. `language_preference=auto`：Windows 使用 `GetUserDefaultUILanguage` 识别系统显示语言；非 Windows 使用 `LC_ALL` / `LC_MESSAGES` / `LANG`。
3. 只有 `zh-CN`、`zh-SG`、`zh-Hans` 等明确简体中文区域使用简体；`zh-TW`、`zh-HK`、`zh-Hant`、英文、日文及其他所有语言都使用繁体。
4. 无法识别时回退繁体。

设置中手动切换“界面与游戏文字使用简体”后，`language_preference` 会变为 `simplified` 或 `traditional`，以后启动不再被系统语言覆盖。旧版配置没有 `language_preference` 字段；旧版已保存简体时迁移为明确选择简体，旧版默认繁体则进入自动识别模式。
