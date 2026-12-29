import { expect, it } from 'vitest'
import { provenSpeakers } from '../src/lib/names'

const turn = (speaker: string, text: string) => ({ speaker, text })
const claim = (name: string, quote: string) => ({ name, quote })

it('names a voice only with proof from the transcript', () => {
  const turns = [turn('A', "Hi, I'm your host, Lee Park. Sam, how are you?"), turn('B', 'Great, thanks.'),
    turn('C', 'Kim said it would rain.'), turn('A', 'Kim was right.')]
  expect(provenSpeakers(turns, ['Lee Park', 'Sam', 'Kim'], {
    A: claim('Lee Park', 'I\u2019m your host, Lee'), B: claim('Sam', 'Sam, how are you?'), C: claim('Kim', 'Kim said it would rain.'),
  })).toEqual({ A: 'Lee Park', B: 'Likely Sam', C: 'C (unconfirmed)' })
})

it.each([
  ['two voices with one name', { A: claim('Lee', "I'm Lee."), B: claim('Lee', "I'm Lee too."), C: null }],
  ['a first name two candidates share', { A: null, B: null, C: claim('Alex Kim', 'Alex, go on.') }],
  ['invented quotes', { A: claim('Lee', "Hello, I'm Lee."), B: null, C: claim('Lee', '') }],
  ['names outside the list', { A: null, B: claim('Pat', "I'm Lee too."), C: 'Lee' }],
])('leaves %s unconfirmed', (_, claims) => {
  const turns = [turn('A', "I'm Lee."), turn('B', "I'm Lee too. Alex, go on."), turn('C', 'Sure.')]
  expect(Object.values(provenSpeakers(turns, ['Lee', 'Alex Kim', 'Alex Roe'], claims)))
    .toEqual(['A (unconfirmed)', 'B (unconfirmed)', 'C (unconfirmed)'])
})

it('reads introductions in languages without spaces', () => {
  expect(provenSpeakers([turn('A', '大家好，我是李明。')], ['李明'], { A: claim('李明', '我是李明') })).toEqual({ A: '李明' })
})
