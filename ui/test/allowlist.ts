import { afterEach, expect } from 'vitest'
import { refused } from './fake-transport'

// Whatever a test makes the screen send must be what the README tells an app to forward.
afterEach(() => { expect(refused.splice(0)).toEqual([]) })
