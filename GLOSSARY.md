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

### Testing

**Unit test**:
A test of the smallest unit of code, called directly, that depends on no database, network or
outside service.

**Integration test**:
A test that goes through one entry point of the running product, a route or a dashboard page, the
way a customer or a device would.
_Avoid_: API test, UI test

**System test**:
A test that follows a whole customer path across the whole product, starting from sign-up.
_Avoid_: End-to-end test, E2E test, full-stack test

**Independent check**:
The rule that a test's expected value is written out in the test or worked out apart from the
product's code.

**Circular check**:
A check whose expected value comes from the product's own code, so it can only agree with itself.
_Avoid_: Self-validating test, tautological test

**Live check**:
One of a named few tests that reach an outside service's real test mode, run only on request or
on a slow schedule.
_Avoid_: Smoke test, contract test

**Retry**:
One edit to the product's code made to fix a failing test, followed by one run of that test.
_Avoid_: Attempt, fix round

**Rerun**:
A second run of a failing test with no edit made in between.
_Avoid_: Retry

**Unsteady test**:
A test that fails and then passes on a rerun.
_Avoid_: Flaky test, intermittent test

**Regression test**:
A test that pins a fault which once got through, with the input that showed it written out.

**Test first**:
The rule that a test showing the wanted behaviour is written and seen to fail before the code
that makes it pass.
_Avoid_: Test after, test later

**Test handover**:
The moment a test's writer passes a new test on with its failing output. From then on the test
is not edited.
_Avoid_: Handover (unqualified)
