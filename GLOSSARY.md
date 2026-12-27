# PidgeIoT

An edge-native IoT platform: devices report through it, and people manage their fleets on it.

## Language

### Schema

**Migration**:
The operator-applied file under `infra/migrations/`, and the intended way a schema change reaches
staging and production.
_Avoid_: Bootstrap

**Ensure**:
The per-isolate check that the schema the deployed code needs is present, creating only what is
missing.
_Avoid_: Bootstrap, lazily applied, lazy DDL, belt-and-suspenders

### Who uses it

**Maker**:
A company that builds hardware and ships it with PidgeIoT on board. The maker is PidgeIoT's
customer.
_Avoid_: Customer (unqualified), partner, reseller, OEM

**End customer**:
A maker's own customer: the business that runs the units the maker shipped.
_Avoid_: Customer (unqualified), client, tenant

**Maker-held plan**:
One plan that the maker holds and pays for, covering every unit the maker ships.
_Avoid_: Reseller plan, partner plan, master account

**Customer-held plan**:
A plan that an end customer holds and pays for, covering only that end customer's units.
_Avoid_: Sub-account, child plan
