export const MEASURED_ON = '19 November 2026'
export const MEASURED_MB = { mrow: 33, mrowPeak: 79, tab: 157, fiveTabs: 444, chromeWithFiveTabs: 903 }

const [, MONTH = '', YEAR = ''] = MEASURED_ON.split(' ')
export const MEASURED_MONTH = MONTH
export const MEASURED_IN = `${MONTH} ${YEAR}`
