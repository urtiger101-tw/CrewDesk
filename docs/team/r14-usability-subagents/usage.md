# R14 使用方式

- 從右上角選單開啟 **Controller…**。填入任務、工作資料夾、允許修改的範圍與已登錄 Agents，選擇中控模型及推理程度。先產生並檢查計畫，再按 **Start dispatch** 執行。
- 中控未設定時採本機規則；`auto` 模式在 adapter 不可用時顯示原因並退回本機規則。原有終端與手動派工仍可使用。`luna` 嚴格模式失敗時保留草稿，等待使用者處理。
- Agents 名冊位於 CrewDesk 私有資料目錄的 `controller/agents.json`；adapter 與模式位於 `controller/config.json`。目前介面可設定模型和推理程度；Agent 指令與 adapter 仍需管理者設定。
- 進度介面顯示各任務及 Agent 間的相依訊息。Pause／Stop 停止新增派工，已開始的工作會完成。未知結果不會自動重跑；重新開啟後需先查看狀態。
- 從 **Launch subagent…** 執行不需互動輸入的子代理指令，或使用下列 CLI。輸出即時顯示在浮窗，程序確實退出後自動關閉；多個浮窗可翻頁、展開及捲動。

```text
crewdesk-hub integration subagent launch --pane pN --source my-cli --child task-1 -- PROGRAM ARG...
```

Launch 使用精確 argv，不經 shell；不支援需要終端輸入或回覆核准提示的程式。GUI 的停止按鈕只取消其擁有的子程序。

Claude／Codex hook 需另行設定；這次未安裝全域 hook，也未驗證真實 provider hook。無法確認完成的 stop 事件會保留浮窗；agy 與缺少原生事件的 CLI 使用 Launch 入口以取得真實退出訊號。

驗證範圍與限制見 `delivery.md`、`review.md`、`native-verification.md`。
