import { expect, test } from 'bun:test';
import { filterOf } from './failed.ts';

// As nextest writes it: what a program printed is in it too, with its own marks escaped.
const JUNIT = `<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="nextest-run" tests="5" failures="1" errors="1">
    <testsuite name="terminal::local" tests="2" disabled="0" errors="0" failures="1">
        <testcase name="it_passes" classname="terminal::local" time="0.01">
        </testcase>
        <testcase name="nothing_stays" classname="terminal::local" time="0.01">
            <failure type="test failure">thread &apos;main&apos; panicked</failure>
            <system-out>&lt;/testcase&gt;</system-out>
        </testcase>
    </testsuite>
    <testsuite name="git" tests="3" disabled="0" errors="1" failures="0">
        <testcase name="tests::short" classname="git" time="0.01"/>
        <testcase name="tests::a_retry" classname="git" time="0.01">
            <flakyFailure type="test failure">once</flakyFailure>
        </testcase>
        <testcase name="tests::slow" classname="git" time="120">
            <error type="test timeout"/>
        </testcase>
    </testsuite>
</testsuites>`;

test('names each test that failed with its binary', () => {
  expect(filterOf(JUNIT)).toBe('(binary_id(=terminal::local) & test(=nothing_stays)) | (binary_id(=git) & test(=tests::slow))');
});

test('says nothing when none failed', () => {
  expect(filterOf('<testsuites></testsuites>')).toBe('');
});
