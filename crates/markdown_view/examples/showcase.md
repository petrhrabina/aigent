---
title: Markdown showcase
author: markdown_view
---

# Markdown showcase

A paragraph with *emphasis*, **strong text**, ***both***, ~~strikethrough~~,
`inline code`, a [link to example.com](https://example.com "Example"), an
autolink <https://www.rust-lang.org>, a link to [another file](docs/guide.md#install)
and a jump to the [last section](#the-end). Inline math $e^{i\pi} + 1 = 0$ is
shown as its source. HTML gives <kbd>keys</kbd>, <u>underlined</u> and
<mark>marked</mark> text and H<sub>2</sub>O.

A line with a hard break\
continues here, and this sentence has a footnote[^note] and another one[^second].

## Lists

- First bullet
- Second bullet with `code`
  - Nested bullet
    - Third level
  - Another nested bullet
- Third bullet

5. Ordered list starting at five
6. Second item
   1. Nested ordered item
   2. Another one
7. Third item

- [x] A finished task
- [ ] An open task
- [ ] Another open task with a [link](https://example.com/task)

A loose list:

- First loose item.

  With a second paragraph.

- Second loose item.

## Tables

| Left aligned | Centred | Right aligned | Default |
|:-------------|:-------:|--------------:|---------|
| `a`          | **b**   | 1             | one     |
| longer cell  | *c*     | 22            | two     |
| x            | y       | 333           | [three](#tables) |

## Quotes and alerts

> A block quote with **formatting**.
>
> > A nested quote.
>
> - and a list inside

> [!NOTE]
> Useful information that users should know.

> [!TIP]
> Helpful advice for doing things better.

> [!IMPORTANT]
> Key information users need to know.

> [!WARNING]
> Urgent info that needs immediate attention.

> [!CAUTION]
> Advises about risks or negative outcomes.

## Code

```rust
/// Adds two numbers.
fn add(a: i32, b: i32) -> i32 {
    a + b // a long comment that makes this line wide enough to need horizontal scrolling in a narrow preview pane
}
```

    An indented code block
    with two lines.

```
A fenced block without a language.
```

## Diagrams

```mermaid
flowchart TD
    A[Markdown source] --> B{Parser}
    B -->|blocks| C[Views]
    B -->|mermaid| D[Diagram renderer]
    D --> C
```

```mermaid
sequenceDiagram
    participant Editor
    participant Preview
    Editor->>Preview: document changed
    Preview-->>Editor: first visible line
```

```mermaid
this is not a diagram
```

## Images

![A missing image](images/missing.png)

![Badge one](badge-one.svg) ![Badge two](badge-two.svg)

## Math, HTML and rules

$$
\int_0^1 x^2 \, dx = \frac{1}{3}
$$

<div align="center">
  <b>Centred HTML block</b>
</div>

<details>
<summary>Folded <b>away</b></summary>

Shown after a click on the *summary*.

</details>

<table>
  <tr><td>A cell with</td><td>

- a list

  </td></tr>
</table>

---

## The end

The last section, the target of the jump link at the top.

[^note]: The first footnote, with *formatting*.
[^second]: The second footnote.
