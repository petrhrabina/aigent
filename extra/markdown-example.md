---
title: Markdown example
description: Front matter is shown as a table of its keys and values
tags: [markdown, preview]
related:
  - a value with a structure of its own
  - is shown as its source
---

# Markdown example

Open this file and its preview side by side to see what the preview renders. The chapters 1 to 3
follow the [CommonMark specification](https://spec.commonmark.org/0.31.2/), chapter 4 has the
GitHub extensions, chapter 5 HTML and chapter 6 what the preview does not do.

Jump to: [Blocks](#2-blocks) · [Inlines](#3-inlines) · [GitHub](#4-github-extensions) ·
[HTML](#5-html) · [Limits](#6-what-is-not-rendered)

## 1. Preliminaries

### Tabs

-	A tab after the bullet

	A paragraph of the same item, indented with a tab

### Backslash escapes

\*not emphasized\* \# not a heading \[not a link](/x) \`not code\` \<br/> \\ \| \~ \_ \! \&copy;

A backslash before another character stays: \a \Z \3 \«

### Entity and character references

&amp; &lt; &gt; &quot; &copy; &reg; &trade; &hellip; &mdash; &frac34; &euro; &nbsp; &#35; &#1234; &#x1F600;

Unknown ones stay: &nosuchentity; &#x;

## 2. Blocks

### Thematic breaks

***
---
___
 * * *
- - - - -

### ATX headings

# Level 1
## Level 2
### Level 3
#### Level 4
##### Level 5
###### Level 6

####### Seven signs are a paragraph

#No space, no heading

### Closed with signs ###

### With *emphasis*, `code` and a [link](#atx-headings)

### Setext headings

Level 1 with equals signs
=========================

Level 2 with dashes,
over *two* lines
---

### Indented code

    fn indented() {
        // *not* emphasized, <b>not</b> HTML
    }

    Goes on after a blank line.

### Fenced code

```rust
/// Highlighted by its language.
fn main() {
    let numbers = [1, 2, 3];
    println!("{}", numbers.iter().sum::<i32>());
}
```

~~~python
# Fenced with tildes, so it can contain ```
print("a very long line that does not wrap but scrolls: " + ", ".join(str(number) for number in range(100)))
~~~

````markdown
```
A fence inside a longer fence
```
````

```
No language
```

### File names and highlighted lines

The name of the file is in brackets after the language, the lines to highlight in braces.

```ts  [src/main.rs] {2,4-5}
const width = 1;
const height = 2;

const area = width * height;
console.log(area);
```

A backslash escapes a bracket, and without a language the file gives it:

```{1} [tasks/[key\].rs]
let the_line_goes_on_to_the_edge_also_when_the_code_is_wider_than_the_block_and_has_to_be_scrolled = "to its end";
```

### Paragraphs and line breaks

The first line of a paragraph
and the second, joined with a space.

Two spaces at the end  
break the line, and so does a backslash\
at the end.

   Up to three spaces before a paragraph do not count.

### Block quotes

> A quote with *emphasis*
> over two lines
that goes on without the sign.
>
> > A quote in a quote
> >
> > > and one more
>
> - A list
> - in a quote
>
> ```js
> const code = "in a quote";
> ```

### Lists

- A tight
- bullet
- list

* Another
* bullet

+ And another

1. An ordered
2. list

7. Starts
8. at seven

1) With
2) parentheses

- A loose list

- has space

- between its items

1. An item with two paragraphs

   The second paragraph.

   > A quote

       Indented code

   ```toml
   fenced = "code"
   ```

2. Nested lists
   - level two
     - level three
       - level four
         1. numbered
         2. again
   - back at level two

- # A heading in an item
- - A list right in an item
-
- The item above is empty

### Link reference definitions

[reference]: https://example.com/reference "Title of the reference"
[Mixed Case]: <https://example.com/with spaces> 'Single quotes'
[picture]: images/example.svg (Title in parentheses)

The definitions above this line are not shown.

## 3. Inlines

### Code spans

`code`, `` code with a ` in it ``, ` `` `, `<b> &amp; *raw*`

### Emphasis and strong emphasis

*Asterisks* and _underscores_, **strong** and __strong__, ***both*** and ___both___, **strong with
*emphasis* in it**, *emphasis with **strong** in it*, *intra*word, but not snake_case_words, 2 * 3 * 4.

### Links

- [Inline](https://example.com), [with a title](https://example.com "The title"),
  [in angle brackets](<https://example.com/a b>), [with (parentheses)](https://example.com/a_(b))
- [To a file](../README.md), [to a line](../README.md#L5), [to a heading here](#block-quotes)
- [Full reference][reference], [collapsed][], [reference], [mixed case]
- [With *emphasis*, `code` and ![a picture](images/example.svg)](https://example.com)
- [No such reference][nowhere] stays as it is written

[collapsed]: https://example.com/collapsed

### Images

![A picture](images/example.svg "Aigent")

![By reference][picture]

![One](images/example.svg) ![next to](images/example.svg) ![the other](images/example.svg)

![A picture that is not there shows this text](images/missing.png)

![A picture from the web](https://github.com/petrhrabina/aigent/actions/workflows/ci.yml/badge.svg)

[![A picture that is a link](images/example.svg)](https://example.com)

### Autolinks

<https://example.com/path?query=1#fragment> and <mail@example.com>

Bare addresses are links as well: https://example.com/path?query=1#fragment, www.example.com and
mail@example.com. The punctuation around one is not (see https://example.com/a_(b)). Not links are
`https://example.com` in code, README.md, icon@2x.png and package@1.2.3.

## 4. GitHub extensions

### Tables

| Left | Centre | Right | None |
| :--- | :----: | ----: | ---- |
| a | b | 1 | `code` |
| **strong** | [link](#tables) | 22 | a \| in a cell |
| short row |
| a longer text that shows how a column gets wider with what is in it and then wraps | ~~gone~~ | 333 | x<br>y |

No outer pipes | are needed
--- | ---
one | two

### Task lists

- [x] Done
- [ ] Open
  - [x] Nested
1. [ ] In an ordered list

### Strikethrough

~~Two tildes~~ and ~one tilde~

### Footnotes

A footnote[^1], one with a name[^name] and the first again[^1].

[^1]: The first footnote.
[^name]: A footnote with *formatting*

    and a second paragraph.

### Alerts

> [!NOTE]
> Useful information.

> [!TIP]
> Advice.

> [!IMPORTANT]
> Key information.

> [!WARNING]
> Needs attention.

> [!CAUTION]
> Risks of an action.

### Heading attributes

#### A heading with an id of its own {#own-id}

[A link to it](#own-id)

### Math

In a line of text, $e^{i\pi} + 1 = 0$ or $\sum_{i=1}^n i = \frac{n(n+1)}{2}$, and as a block:

$$
\int_0^1 x^2 \, dx = \frac{1}{3}
$$

$$
f(x) = \begin{cases} 1 & x > 0 \\ 0 & \text{otherwise} \end{cases}
$$

What is not TeX is shown as its source: $\nosuchcommand{x}$

### Mermaid diagrams

```mermaid
flowchart LR
    A[Markdown] --> B{Has a diagram?}
    B -->|yes| C[Mermaid]
    B -->|no| D[Text]
    C --> E[Preview]
    D --> E
```

```mermaid
sequenceDiagram
    participant Editor
    participant Preview
    Editor->>Preview: the text changed
    Preview-->>Editor: scrolled to line 42
```

```mermaid
stateDiagram-v2
    [*] --> Hidden
    Hidden --> Shown: button
    Shown --> Hidden: button
```

```mermaid
this is not a diagram, so the preview says why
```

## 5. HTML

### Details

<details>
<summary>A <b>folded</b> section</summary>

With **Markdown** in it:

1. a list
2. and code

```rust
let folded = true;
```

<details><summary>And another one inside</summary>The end.</details>

</details>

<details open>
<summary>Unfolded from the start</summary>

The attribute `open` does it.

</details>

### Alignment and pictures

<h4 align="center">A heading in the centre</h4>

<p align="center">
  <img src="images/logo.png" width="80" alt="80 pixels wide">
  <img src="images/logo.png" height="40" alt="40 pixels high"><br>
  <i>Two pictures and a line in the centre</i>
</p>

<div align="right">

On the right, with **Markdown**

</div>

<img src="images/screenshot.png" width="50%" alt="Half of the width">

### Formatting

<b>b</b>, <strong>strong</strong>, <i>i</i>, <em>em</em>, <s>s</s>, <del>del</del>, <u>u</u>,
<ins>ins</ins>, <mark>mark</mark>, <small>small</small>, H<sub>2</sub>O, x<sup>2</sup>,
<code>code</code>, <kbd>Ctrl</kbd>+<kbd>C</kbd>, <samp>samp</samp>, <var>var</var>,
<a href="https://example.com" title="Title">a link</a><br>and a new line after `<br>`

### Blocks

<ul>
  <li>A bullet list</li>
  <li>with an ordered one
    <ol start="3">
      <li>from three</li>
      <li>on</li>
    </ol>
  </li>
</ul>

<blockquote>A quote</blockquote>

<pre lang="rust"><code>let quoted = 1 &lt; 2;
</code></pre>

<dl>
  <dt>Term</dt>
  <dd>What it means</dd>
</dl>

<hr>

<table>
  <caption>A table with blocks in its cells</caption>
  <thead>
    <tr><th>What</th><th>How</th><th align="center">Picture</th></tr>
  </thead>
  <tbody>
    <tr>
      <td>A list</td>
      <td>

- one
- two

  </td>
      <td align="center"><img src="images/logo.png" width="40"></td>
    </tr>
    <tr>
      <td>Code</td>
      <td>

```rust
fn cell() {}
```

  </td>
      <td></td>
    </tr>
  </tbody>
</table>

<table>
  <tr><th rowspan="2">Two rows</th><th colspan="2">Two columns</th></tr>
  <tr><td>one</td><td>two</td></tr>
</table>

### What is left out

<!-- A comment -->
<script>alert("not run")</script>
<style>p { color: red }</style>

There is a comment, a script and a style above this line.

### What is not HTML

`Vec<String>` without the code span is Vec<String>, and the tag stays.

<a name="html-anchor"></a>

This paragraph has an anchor in front of it: [a link to it](#html-anchor).

## 6. What is not rendered

- Emoji by name stay as they are: :smile: (the character works: 😄)
- `sub` and `sup` are only smaller
- `style` and `class` are ignored: <span style="color: red">not red</span>
