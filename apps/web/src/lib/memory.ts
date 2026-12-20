// The memory measurement behind "Lighter than one GitHub tab". The method is the note under the figure
// in components/figures.tsx. To re-measure, change the two constants below (and that note's hardware and
// pull requests if they changed); every sentence on the site that states these numbers reads them from here.

/** The day it was measured. */
export const MEASURED_ON = '19 November 2026'
/** Whole megabytes: Mrow (and the most it reached), one GitHub tab, five tabs, and Chrome around those five. */
export const MEASURED_MB = { mrow: 33, mrowUpTo: 79, tab: 157, fiveTabs: 444, chrome: 903 }

const [, MONTH = '', YEAR = ''] = MEASURED_ON.split(' ')
/** "November", for a cell with no room for the day. */
export const MEASURED_MONTH = MONTH
/** "November 2026". */
export const MEASURED_IN = `${MONTH} ${YEAR}`
