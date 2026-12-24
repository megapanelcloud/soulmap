// Tells the viewer when the map server cannot be reached or is too busy: every request of the web
// app goes through fetch, so one look at its answers is enough.
import {reactive} from "vue";

/** `problem`: null, "offline" or "busy". */
export const connection = reactive({problem: null});

const RETRY_MILLIS = 3000;
const BUSY_MILLIS = 4000;
let busyUntil = 0;
let retry = null;

export function watchConnection() {
	const fetchOnce = window.fetch.bind(window);
	window.fetch = async (...request) => {
		try {
			const response = await fetchOnce(...request);
			report(response.status);
			return response;
		} catch (error) {
			if (error?.name !== "AbortError") report(0);
			throw error;
		}
	};
}

// 502 and 504: a reverse proxy in front of a map server that is not there.
function report(status) {
	if (status === 429 || status === 503) {
		busyUntil = Date.now() + BUSY_MILLIS;
		connection.problem = "busy";
	} else if (status === 0 || status === 502 || status === 504) {
		connection.problem = "offline";
	} else if (connection.problem === "offline" || Date.now() >= busyUntil) {
		connection.problem = null;
	}
	if (connection.problem && !retry) retry = setTimeout(tryAgain, RETRY_MILLIS);
}

// With live updates running nothing else may ask for a while.
function tryAgain() {
	retry = null;
	if (connection.problem) window.fetch("settings.json", {cache: "no-store"}).catch(() => {});
}
