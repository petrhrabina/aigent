/**
 * The tests that failed in a run of nextest, as a filter that runs them again:
 *
 *     bun .github/scripts/failed.ts junit.xml
 *
 * Prints nothing when the file names none, as after a build that has not finished.
 */
const unescape = (text: string): string => text.replaceAll('&lt;', '<').replaceAll('&gt;', '>').replaceAll('&quot;', '"').replaceAll('&apos;', "'").replaceAll('&amp;', '&');

const attribute = (tag: string, name: string): string => unescape(new RegExp(`(?:^|\\s)${name}="(?<value>[^"]*)"`, 'u').exec(tag)?.groups?.value ?? '');

export const filterOf = (junit: string): string =>
  junit
    .matchAll(/<testsuite (?<suite>[^>]*)>(?<body>[\s\S]*?)<\/testsuite>/gu)
    .flatMap(({ groups }) => {
      const binary = attribute(groups?.suite ?? '', 'name');

      return (groups?.body ?? '')
        .matchAll(/<testcase (?<test>[^>]*[^/])>(?<result>[\s\S]*?)<\/testcase>/gu)
        .filter((test) => /<(?:failure|error)[\s>]/u.test(test.groups?.result ?? ''))
        .map((test) => `(binary_id(=${binary}) & test(=${attribute(test.groups?.test ?? '', 'name')}))`);
    })
    .toArray()
    .join(' | ');

if (import.meta.main) {
  process.stdout.write(filterOf(await Bun.file(Bun.argv[2] ?? '').text()));
}
