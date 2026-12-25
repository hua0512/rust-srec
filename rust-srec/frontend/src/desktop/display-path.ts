/** `path` with the user's folder on macOS and Linux written as `~`. */
export function displayPath(path: string): string {
  return path.replace(/^\/(?:home|Users)\/[^/]+(?=\/|$)/, '~');
}
