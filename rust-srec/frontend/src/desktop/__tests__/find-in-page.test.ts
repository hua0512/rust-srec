import { findText } from '../find-in-page';

function find(html: string, query: string): string[] {
  document.body.innerHTML = html;
  return findText(document.body, query).map(String);
}

describe('findText', () => {
  it('finds text that runs through inline elements, in any case', () => {
    expect(
      find('<p>Now <b>Rec</b><i>ord</i>ing, recorded</p>', 'RECORD'),
    ).toEqual(['Record', 'record']);
  });

  it('does not join the ends of separate lines', () => {
    const html = '<p>Live now</p><p>here</p><span>a<br>b</span>';
    expect(find(html, 'nowhere')).toEqual([]);
    expect(find(html, 'now here')).toEqual([]);
    expect(find(html, 'ab')).toEqual([]);
  });

  it('leaves out what is not shown', () => {
    expect(
      find(
        `<p style="display: none">live</p>
         <p style="visibility: hidden">live</p>
         <p class="sr-only">live</p>
         <div data-find-ignore>live</div>
         <p>is live</p>`,
        'live',
      ),
    ).toEqual(['live']);
  });

  it('takes the characters of the query as they are', () => {
    expect(find('<p>any% (a+b) 1.5 1x5</p>', '1.5')).toEqual(['1.5']);
    expect(find('<p>any% (a+b) 1.5 1x5</p>', '(a+b)')).toEqual(['(a+b)']);
    expect(find('<p>text</p>', '  ')).toEqual([]);
  });
});
