# File imports

### Execution evidence

A provider may report both a price per unit and a gross amount. For
example, a KuCoin fill uses size times execution price. For an order
summary use the average fill price, never the limit. Coinbase Pro reports
a signed net total, so remove the effect of the fee before comparing.
For cash totals expressed in cents the shared check allows normal rounding
by half a cent. For whole JPY, KRW, CLP and HUF amounts this allowance
is half a unit. Outside that rounding allowance the difference must fit
within 0.1% of the gross amount and either 0.01 fiat units or 0.00000001
crypto units. For a price printed with 2 to 40 decimal places, half of
its last decimal place times quantity can replace that absolute limit.
These checks do not change the booked amounts.
A market value or prior tax valuation is never an execution cross-check.
