`Dom::comments()` returns a page's comments, replies and forum posts apart from
its article, as `Comment`s with the element, author, date, text (without the
author line, avatar, actions or replies), depth and the index of the comment
each one replies to. It reads Schema.org `Comment` / `Answer` microdata,
microformats, WordPress, Drupal and Disqus markup, and the post markup of
Discourse, XenForo, vBulletin, Invision Community, Flarum, Stack Exchange and
Hacker News. `main_content()` is unchanged: it leaves comment sections out, so
the two give the article and its discussion as separate documents (remove the
comments' nodes first to drop them where the main content takes them in). On
WCXB's forum pages, `main_content()` plus the comments outside it scores a
word F1 of 0.675 (dev) and 0.806 (test), against 0.577 and 0.695 for
`main_content()` alone ([#202](https://github.com/iamsaquib8/domq/issues/202)).
