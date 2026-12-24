/** `location.reload`, which jsdom neither runs nor lets a test replace. */
export function reloadPage(): void {
  window.location.reload();
}
