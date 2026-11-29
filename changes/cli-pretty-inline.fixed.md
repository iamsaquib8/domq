CLI: `-p` starts a new line only around block elements and keeps text and
inline elements together, wrapping long lines at 80 columns only where the
source has a space. The pretty-printed HTML now reads the same as the input:
`<span>a</span><span>b</span>` no longer gains a space between `a` and `b`,
nor `<b>world</b>,` one before the comma. Whitespace inside `<pre>`,
`<textarea>`, `<script>`, `<style>`, `<title>` and the like is kept byte for
byte, as before ([#153](https://github.com/iamsaquib8/domq/issues/153)).
