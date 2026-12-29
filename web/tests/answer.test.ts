import { expect, it } from 'vitest'
import { formatted } from '../src/Questions'

it('shows bold text, headings and bullets from Gemini', () => {
  expect(formatted('## Main **points**\n* At **1:33**, she stops.\n  - Then 2 * 3 * 4.')).toEqual([
    { text: 'Main points', bold: true }, { text: '\n\u2022 At ', bold: false }, { text: '1:33', bold: true },
    { text: ', she stops.\n  \u2022 Then 2 * 3 * 4.', bold: false },
  ])
})

it('leaves unfinished marks and plain text alone', () => {
  expect(formatted('A ** b\n**open')).toEqual([{ text: 'A ** b\n**open', bold: false }])
})
