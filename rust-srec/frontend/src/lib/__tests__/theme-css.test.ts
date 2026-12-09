import { parseImportedThemeCss, sanitizeCssVarValue } from '../theme-css';

describe('theme-css', () => {
  it('parses :root, :host, multiple blocks, and wraps legacy v3 bare HSL triplets', () => {
    const css = `
      /* comment */
      :root, :host {
        --background: 0 0% 100%;
        --primary: oklch(0.62 0.21 38);
      }
      :root {
        --radius: 0.75rem;
      }
      .dark {
        --background: 222.2 84% 4.9%;
        --primary: #3b82f6;
      }
    `;

    const result = parseImportedThemeCss(css);

    expect(result.count).toBe(5);
    expect(result.skippedCount).toBe(0);
    expect(result.theme.light).toEqual({
      background: 'hsl(0 0% 100%)',
      primary: 'oklch(0.62 0.21 38)',
      radius: '0.75rem',
    });
    expect(result.theme.dark).toEqual({
      background: 'hsl(222.2 84% 4.9%)',
      primary: '#3b82f6',
    });
  });

  it('rejects empty/garbage CSS and strips unsafe CSS injection values', () => {
    expect(parseImportedThemeCss('not css at all').count).toBe(0);

    const malicious = `
      :root {
        --primary: #112233;
        --evil-url: url(https://evil.example/leak);
        --evil-import: @import "https://evil.example/a.css";
        --evil-unbalanced: oklch(0.5 0.2 30;
      }
    `;
    const parsed = parseImportedThemeCss(malicious);

    expect(parsed.theme.light).toEqual({ primary: '#112233' });
    expect(parsed.skippedCount).toBe(3);
  });

  it('strips a trailing semicolon and blocks rule-breakout tokens in sanitizeCssVarValue', () => {
    expect(sanitizeCssVarValue('  oklch(0.65 0.2 40); ')).toBe(
      'oklch(0.65 0.2 40)',
    );
    expect(sanitizeCssVarValue('#ff0000 } body { display: none')).toBeNull();
  });
});
