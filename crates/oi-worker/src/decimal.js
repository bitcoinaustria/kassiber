// Fixed-point operations over plain decimal strings. No intermediate Number
// conversion. Division requires an explicit scale and rounds ties to even.
(() => {
    // Cached prices can have 19 integer and 308 fractional digits.
    // Allow room for the product with an exact asset amount as well.
    const maxOperandLength = 512;
    function parse(value) {
        if (typeof value !== "string" || value.length > maxOperandLength ||
            !/^-?[0-9]+(?:\.[0-9]+)?$/.test(value)) throw Error("decimal");
        const [whole, fraction = ""] = value.split(".");
        return [BigInt(whole + fraction), fraction.length];
    }
    function format(n, scale) {
        const digits = String(n < 0n ? -n : n).padStart(scale + 1, "0");
        return (n < 0n ? "-" : "") + (scale ?
            digits.slice(0, -scale) + "." + digits.slice(-scale) : digits);
    }
    const pow = n => 10n ** BigInt(n);
    function sum(x, y, sign) {
        const [a, i] = parse(x), [b, j] = parse(y), k = Math.max(i, j);
        return format(a * pow(k-i) + sign * b * pow(k-j), k);
    }
    return {
        add: (x, y) => sum(x, y, 1n),
        sub: (x, y) => sum(x, y, -1n),
        mul(x, y) {
            const [a, i] = parse(x), [b, j] = parse(y);
            return format(a*b, i+j);
        },
        div(x, y, scale) {
            if (!Number.isInteger(scale) || scale < 0 || scale > 64) throw Error("scale");
            const [a, i] = parse(x), [b, j] = parse(y);
            const n = (a < 0n ? -a : a) * pow(j+scale);
            const d = (b < 0n ? -b : b) * pow(i);
            let q = n/d;
            const r = (n%d)*2n;
            if (r > d || (r === d && q%2n !== 0n)) q++;
            return format((a < 0n) !== (b < 0n) ? -q : q, scale);
        }
    };
})()
