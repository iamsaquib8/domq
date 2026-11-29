CLI: `domq lint` no longer reports content that is not on the page: elements
inside a `hidden` or `aria-hidden="true"` element skip the `img-alt`,
`empty-link`, `empty-button` and `heading-order` checks, and `<template>`
content gets its own ids and heading order, so it no longer collides with the
document's ([#147](https://github.com/iamsaquib8/domq/issues/147)).
