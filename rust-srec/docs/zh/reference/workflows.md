# 工作流参考

本页说明 JSON 定义、执行状态、重试和 API 取消操作。后处理阶段与文件传递见[设置后处理](../concepts/pipeline.md)。

## 步骤 {#步骤}

每个步骤选择以下定义形式之一。`remux`、`thumbnail`、`rclone` 等具体操作见[操作参考](./processors.md)。

| 步骤类型 | 说明 |
|---------|------|
| `preset` | 按 `name` 精确匹配并运行对应的操作预设。如果找不到同名预设，该名称会被当作处理器 ID 处理，因此 `{"type": "preset", "name": "thumbnail"}` 仍会以默认配置运行 `thumbnail` 处理器。 |
| `workflow` | 按 `name` 精确匹配对应工作流，并将其展开为子 DAG。如果找不到同名工作流，整个处理管道会失败。 |
| `inline` | 使用 DAG 中内嵌的配置运行处理器 |

## DAG 定义 {#dag-定义}

```json
{
  "name": "Post-Process",
  "steps": [
    {
      "id": "remux",
      "step": {"type": "preset", "name": "remux"},
      "depends_on": []
    },
    {
      "id": "thumbnail",
      "step": {"type": "preset", "name": "thumbnail"},
      "depends_on": ["remux"]
    },
    {
      "id": "upload",
      "step": {"type": "preset", "name": "upload"},
      "depends_on": ["remux", "thumbnail"]
    },
    {
      "id": "cleanup",
      "step": {"type": "preset", "name": "delete_source"},
      "depends_on": ["upload"]
    }
  ]
}
```

步骤也可以直接内联配置操作，而不是引用操作预设：

```json
{
  "id": "thumbnail",
  "step": {
    "type": "inline",
    "processor": "thumbnail",
    "config": {
      "timestamp_secs": 10,
      "width": 640,
      "quality": 2
    }
  },
  "depends_on": ["remux"]
}
```

## 步骤选项 {#步骤选项}

以下两个选项默认关闭，与 `depends_on` 同级：

```json
{
  "id": "thumbnail",
  "step": {"type": "preset", "name": "thumbnail"},
  "depends_on": ["remux"],
  "continue_on_failure": true,
  "pass_to_next_stage": true
}
```

- `continue_on_failure`：步骤失败且自动重试次数用完后，工作流继续运行。如果该步骤本应传出输入文件的某个版本（`remux`、`metadata`、`merge`、`ass_burnin`，以及开启了 **透传输入** 的 `danmaku_factory`），后面的步骤会收到它的输入文件；否则不会从它那里收到任何文件。该步骤以 `FAILED` 结束，并带有 `continued_after_failure: true`；重试工作流时不会重新运行它。
- `pass_to_next_stage`：除了传给后面的步骤，还把该步骤的输出传给下一阶段。工作流最后几个步骤的输出无需设置就会传给下一阶段。已被后续步骤删除或移走的输出不会传出。

在 `workflow` 步骤上，`continue_on_failure` 作用于该工作流的每个步骤，`pass_to_next_stage` 只作用于它最后的几个步骤。参见[下一阶段会收到什么](../concepts/pipeline.md#下一阶段会收到什么)和[允许失败的步骤](../concepts/pipeline.md#允许失败的步骤)。

## 执行状态 {#执行状态}

```mermaid
stateDiagram-v2
    [*] --> Pending
    Pending --> Processing: 开始
    Processing --> Completed: 成功
    Processing --> Failed: 失败
    Failed --> Processing: 重试
    Pending --> Cancelled: 取消
    Processing --> Cancelled: 取消
    Cancelled --> Processing: 重试
    Completed --> [*]
    Failed --> [*]
    Cancelled --> [*]
```

以上是工作流执行的状态（`PENDING`、`PROCESSING`、`COMPLETED`、`FAILED`、`CANCELLED`）。每个步骤还会先处于 `BLOCKED`，直到其依赖的所有步骤都已完成（或在设置了 `continue_on_failure` 的情况下失败），然后在创建任务前处于 `PENDING`。依赖步骤失败且未设置该选项，或所在工作流失败或被取消时，该步骤以 `CANCELLED` 结束。

在工作流页面中，正在等待空闲工作线程的步骤显示为 **排队中**，任务正在执行的步骤显示为 **运行中**；任务上报进度时还会显示进度条。

## 按步骤设置重试与超时 {#按步骤设置重试与超时}

工作流步骤可以在定义中单独配置重试次数与超时时间：

```json
{
  "id": "upload",
  "step": {"type": "preset", "name": "upload"},
  "depends_on": ["remux"],
  "retry": {"max_attempts": 3, "backoff_secs": 60},
  "timeout_secs": 7200
}
```

- `retry.max_attempts` 包含首次运行，因此 `3` 表示最多自动重试两次；`1` 或不设置 `retry` 表示不重试。`retry.backoff_secs`（默认 60）是第二次尝试前的等待时间，之后每次翻倍，最长六小时。
- `timeout_secs` 限制该步骤任务单次尝试的最长运行时间，覆盖工作线程池的默认超时；对于 `execute` 步骤，也会同时覆盖命令超时。

当某次尝试失败或超时且仍有剩余重试次数时，任务会记录为失败，并在 `retry_after` 中写入下一次尝试的时间。任务页会将其显示为等待重试，附带倒计时与下一次尝试序号；工作流页面中该步骤也会显示为 **等待重试** 并展示相同倒计时。只要还有自动重试次数，就不会发送失败通知。在此期间，该步骤保持等待，工作流不会结束（当仅剩排队中或等待重试的步骤时显示为 **待处理**），下游步骤也不会被取消。重试会在到期后约 15 秒内启动，即使中途重启后端也会如期执行。

对于上传步骤（`rclone`、`rship`、`baidupcs`、`aliyunpan` 和 `clouddrive2`），将 `retry.max_attempts` 设为大于 `1` 后，会由工作流步骤统一接管重试，跳过处理器自身的运行内重试，从而在退避等待期间释放上传名额。遇到不可重试的错误（如输入或配置无效、远程路径不存在、凭据或权限被拒绝）时，任务会立即失败而不再重试。

当重试次数用完或遇到不可重试错误时，系统才会发送失败通知并按上文规则影响工作流状态，同时仍支持手动重试。取消工作流会放弃所有待执行的重试。工作流编辑器的步骤对话框在 **重试与超时** 分组下提供这两项配置。

## 取消运行中的管道 {#取消运行中的管道}

`DELETE /api/pipeline/{pipeline_id}` 用于取消处理管道。当该 ID 指向一次 DAG 执行时，服务端会取消正在运行的步骤任务，并将该 DAG 标记为已取消的终态。等待该 DAG 的会话会随之结束等待，管道在重启后也仍保持已取消状态。

已取消的 DAG 之后可以重试。重试会重新运行处于失败或已取消状态的步骤，已完成的步骤不会重复执行。

该请求是幂等的：无论 ID 未匹配到任何管道，还是对应的 DAG 已处于终态，都会返回 `cancelled_count: 0` 而不是报错。
