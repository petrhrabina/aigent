import phcs from '@ph/phcs';

export default [
  ...phcs({ scope: '@claude-hooks/' }),
  {
    name: 'only the answer of a hook goes to stdout, console.log would break it',
    files: ['packages/{ask,cli,commit,fs,guard,hook,plan,worktree}/**/*.ts'],
    rules: { 'no-console': 'error' },
  },
  {
    name: 'a test makes a new repository for each case, and its set-up is one call in another',
    files: ['packages/**/*.test.ts'],
    rules: { 'unicorn/max-nested-calls': 'off', 'unicorn/no-top-level-assignment-in-function': 'off' },
  },
  {
    name: 'a step with a name is easier to read than one long function, also when it is called once',
    files: ['packages/{flow,plan}/*.ts'],
    rules: { 'phcs/no-single-call-function': 'off', complexity: ['error', 10] },
  },
];
