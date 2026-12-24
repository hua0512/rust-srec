// Texts of the few surfaces the shell words itself. Tray, notifications and
// the question before quitting come from the backend process.

const en = {
  cut: 'Cut',
  copy: 'Copy',
  paste: 'Paste',
  selectAll: 'Select All',
  openLink: 'Open Link in Browser',
  copyLink: 'Copy Link',
  unsavedTitle: 'Unsaved changes',
  unsavedMessage: 'Leave this page without saving your changes?',
  leave: 'Leave',
  stay: 'Stay',
  stoppedTitle: 'Recording has stopped',
  stoppedBody:
    'Rust-Srec could not keep its recorder running. Open the app to see why.',
};

const zhCN: typeof en = {
  cut: '剪切',
  copy: '复制',
  paste: '粘贴',
  selectAll: '全选',
  openLink: '在浏览器中打开链接',
  copyLink: '复制链接',
  unsavedTitle: '有未保存的更改',
  unsavedMessage: '不保存更改就离开此页面吗？',
  leave: '离开',
  stay: '留下',
  stoppedTitle: '录制已停止',
  stoppedBody: 'Rust-Srec 无法让录制程序保持运行。请打开应用查看原因。',
};

let texts = en;

export function setTextLocale(locale: string): void {
  texts = locale === 'zh-CN' ? zhCN : en;
}

export function text(key: keyof typeof en): string {
  return texts[key];
}
