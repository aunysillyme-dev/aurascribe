interface Question {
  name: string
  acceptedAnswer: { text: string }
}

// Use the page's structured data so readers and crawlers see the same answers.
const schema = globalThis.document?.getElementById('faq')?.textContent
const questions: Question[] = schema ? JSON.parse(schema).mainEntity : []

export const faqs = questions.map(({ name, acceptedAnswer }) => ({
  question: name,
  answer: acceptedAnswer.text,
}))
