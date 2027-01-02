// Generated from prediction_market_batch.spec.xdr - BatchMarket interface v0.1.0
// DO NOT EDIT. Re-run codegen to update.

import * as __gh_protocol from "@thruputchain/protocol";
import * as __gh_protocol_utils from "@thruputchain/protocol/utils";
import * as __gh_contract_spec from "@thruputchain/contract-spec";
import * as __gh_client_contract from "@thruputchain/client/contract";

const __gh_s = __gh_contract_spec.contractSpecString;

const __gh_entrypoints = {
  BatchMarket: {
    v0_1: {
      cancel: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("485aadc4cc74e8d7"),
      ),
      claim: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("81b9f492420cf496"),
      ),
      clear: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("70e00792c8c6e90a"),
      ),
      clearing: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("819573b8d1592ec9"),
      ),
      config: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("4403a29d2fad2bd3"),
      ),
      currentBatch: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("8d1b571a40a8b7f9"),
      ),
      depth: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("e1c267454658badb"),
      ),
      initialize: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("02f7bb8059decf58"),
      ),
      order: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("429059078402a10a"),
      ),
      outcome: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("0b25f1071c62f166"),
      ),
      redeem: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("a31eb934e9579d86"),
      ),
      resolve: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("e7b7039ea5fb404a"),
      ),
      settle: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("fc6ea8a59a2271a3"),
      ),
      start: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("9485ec58a568a41e"),
      ),
      submit: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("f6613f5d2a56fc3c"),
      ),
    },
  },
} as const;

export namespace prediction_market_batch {
  export namespace v0_1 {
    export namespace engine {
      export interface Boundary {
        side: __gh_codegen.prediction_market_batch$v0_1$engine$Side;
        available: bigint;
        requested: bigint;
      }

      export interface Clearing {
        pairs: bigint;
        yes_price: bigint | null;
        boundary: __gh_codegen.prediction_market_batch$v0_1$engine$Boundary | null;
      }

      export interface Settlement {
        numerator: bigint;
        denominator: bigint;
        refund: bigint;
        win: bigint;
        void: bigint;
      }

      export type Side = 1n | 2n;
    }

    export namespace market {
      export interface Config {
        question: string;
        collateral: __gh_protocol.ContractAddress;
        resolver: __gh_protocol.ContractAddress;
        window_len: bigint;
        close: bigint;
        deadline: bigint;
      }

      export type Error =
        | 1n
        | 2n
        | 3n
        | 4n
        | 5n
        | 6n
        | 7n
        | 8n
        | 9n
        | 10n
        | 11n
        | 12n
        | 13n
        | 14n;

      export interface Order {
        owner: __gh_protocol.ContractAddress;
        batch: bigint;
        side: __gh_codegen.prediction_market_batch$v0_1$engine$Side;
        limit: bigint;
        quantity: bigint;
      }

      export type Outcome = 1n | 2n | 3n;

      export interface Cancelled extends __gh_client_contract.DecodedContractEvent<
        "Cancelled",
        { id: __gh_client_contract.FixedBytes<32> },
        { refund: bigint }
      > {}

      export interface CancelledFilter {
        id?: __gh_client_contract.ContractEventFilterValue<
          __gh_client_contract.FixedBytes<32>
        >;
      }

      export interface Cleared extends __gh_client_contract.DecodedContractEvent<
        "Cleared",
        { batch: bigint },
        { clearing: __gh_codegen.prediction_market_batch$v0_1$engine$Clearing }
      > {}

      export interface ClearedFilter {
        batch?: __gh_client_contract.ContractEventFilterValue<bigint>;
      }

      export interface Redeemed extends __gh_client_contract.DecodedContractEvent<
        "Redeemed",
        { owner: __gh_protocol.ContractAddress },
        {
          outcome: __gh_codegen.prediction_market_batch$v0_1$market$Outcome;
          payout: bigint;
        }
      > {}

      export interface RedeemedFilter {
        owner?: __gh_client_contract.ContractEventFilterValue<__gh_protocol.ContractAddress>;
      }

      export interface Resolved extends __gh_client_contract.DecodedContractEvent<
        "Resolved",
        {},
        { outcome: __gh_codegen.prediction_market_batch$v0_1$market$Outcome }
      > {}

      export type ResolvedFilter = globalThis.Record<string, never>;

      export interface Settled extends __gh_client_contract.DecodedContractEvent<
        "Settled",
        { id: __gh_client_contract.FixedBytes<32> },
        {
          owner: __gh_protocol.ContractAddress;
          settlement: __gh_codegen.prediction_market_batch$v0_1$engine$Settlement;
        }
      > {}

      export interface SettledFilter {
        id?: __gh_client_contract.ContractEventFilterValue<
          __gh_client_contract.FixedBytes<32>
        >;
      }

      export interface Submitted extends __gh_client_contract.DecodedContractEvent<
        "Submitted",
        { id: __gh_client_contract.FixedBytes<32> },
        { order: __gh_codegen.prediction_market_batch$v0_1$market$Order }
      > {}

      export interface SubmittedFilter {
        id?: __gh_client_contract.ContractEventFilterValue<
          __gh_client_contract.FixedBytes<32>
        >;
      }
    }
  }
}

export namespace thruput_erc20_if {
  export namespace v0_1 {
    export namespace error {
      export type ERC20Error = 1n | 2n | 3n | 4n | 5n | 100n;
    }
  }
}

export namespace BatchMarket {
  export namespace v0_1 {
    export interface CancelArgs {
      id: __gh_client_contract.FixedBytes<32>;
    }
    export type CancelResult = void;

    export interface ClaimArgs {
      owner: __gh_protocol.ContractAddress;
      outcome: __gh_codegen.prediction_market_batch$v0_1$market$Outcome;
    }
    export type ClaimResult = bigint;

    export interface ClearArgs {
      batch: bigint;
    }
    export type ClearResult =
      __gh_codegen.prediction_market_batch$v0_1$engine$Clearing;

    export interface ClearingArgs {
      batch: bigint;
    }
    export type ClearingResult =
      __gh_codegen.prediction_market_batch$v0_1$engine$Clearing | null;

    export type ConfigArgs = void;
    export type ConfigResult =
      __gh_codegen.prediction_market_batch$v0_1$market$Config;

    export type CurrentBatchArgs = void;
    export type CurrentBatchResult = bigint | null;

    export interface DepthArgs {
      batch: bigint;
      side: __gh_codegen.prediction_market_batch$v0_1$engine$Side;
      limit: bigint;
    }
    export type DepthResult = bigint;

    export interface InitializeArgs {
      cfg: __gh_codegen.prediction_market_batch$v0_1$market$Config;
    }
    export type InitializeResult = void;

    export interface OrderArgs {
      id: __gh_client_contract.FixedBytes<32>;
    }
    export type OrderResult =
      __gh_codegen.prediction_market_batch$v0_1$market$Order | null;

    export type OutcomeArgs = void;
    export type OutcomeResult =
      __gh_codegen.prediction_market_batch$v0_1$market$Outcome | null;

    export type RedeemArgs = void;
    export type RedeemResult = bigint;

    export interface ResolveArgs {
      outcome: __gh_codegen.prediction_market_batch$v0_1$market$Outcome;
    }
    export type ResolveResult = void;

    export interface SettleArgs {
      id: __gh_client_contract.FixedBytes<32>;
    }
    export type SettleResult =
      __gh_codegen.prediction_market_batch$v0_1$engine$Settlement;

    export type StartArgs = void;
    export type StartResult = bigint;

    export interface SubmitArgs {
      expectedBatch: bigint;
      side: __gh_codegen.prediction_market_batch$v0_1$engine$Side;
      limit: bigint;
      quantity: bigint;
    }
    export type SubmitResult = __gh_client_contract.FixedBytes<32>;

    export type DeclaredException =
      | {
          kind: "declared";
          name: "Error";
          selector: 0x6ee013fca3c838e4n;
          value: __gh_codegen.prediction_market_batch$v0_1$market$Error;
        }
      | {
          kind: "declared";
          name: "ERC20Error";
          selector: 0xf63c8b1f5e7e2fe0n;
          value: __gh_codegen.thruput_erc20_if$v0_1$error$ERC20Error;
        };
    export type Exception =
      __gh_client_contract.ContractException<DeclaredException>;
  }
}

export const spec: __gh_client_contract.ContractSpec = {
  interfaces: [
    {
      name: __gh_s("BatchMarket"),
      vers: __gh_s("0.1.0"),
      throws: [
        {
          selector: 0x6ee013fca3c838e4n,
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("prediction-market-batch"),
                major: __gh_s("0.1"),
                module_path: __gh_s("prediction_market_batch::market"),
                declared: __gh_s("Error"),
              },
              args: [],
            },
          },
        },
        {
          selector: 0xf63c8b1f5e7e2fe0n,
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("thruput-erc20-if"),
                major: __gh_s("0.1"),
                module_path: __gh_s("thruput_erc20_if::error"),
                declared: __gh_s("ERC20Error"),
              },
              args: [],
            },
          },
        },
      ],
      methods: [
        {
          name: __gh_s("cancel"),
          args: [
            {
              name: __gh_s("id"),
              ty: {
                v: __gh_contract_spec.ContractTypeKind.Array,
                array: {
                  element: { v: __gh_contract_spec.ContractTypeKind.U8 },
                  len: 32n,
                },
              },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Void },
          effect: null,
        },
        {
          name: __gh_s("claim"),
          args: [
            {
              name: __gh_s("owner"),
              ty: { v: __gh_contract_spec.ContractTypeKind.Address },
            },
            {
              name: __gh_s("outcome"),
              ty: {
                v: __gh_contract_spec.ContractTypeKind.Named,
                named: {
                  name: {
                    crate_name: __gh_s("prediction-market-batch"),
                    major: __gh_s("0.1"),
                    module_path: __gh_s("prediction_market_batch::market"),
                    declared: __gh_s("Outcome"),
                  },
                  args: [],
                },
              },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.I128 },
          effect: null,
        },
        {
          name: __gh_s("clear"),
          args: [
            {
              name: __gh_s("batch"),
              ty: { v: __gh_contract_spec.ContractTypeKind.I64 },
            },
          ],
          return_type: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("prediction-market-batch"),
                major: __gh_s("0.1"),
                module_path: __gh_s("prediction_market_batch::engine"),
                declared: __gh_s("Clearing"),
              },
              args: [],
            },
          },
          effect: null,
        },
        {
          name: __gh_s("clearing"),
          args: [
            {
              name: __gh_s("batch"),
              ty: { v: __gh_contract_spec.ContractTypeKind.I64 },
            },
          ],
          return_type: {
            v: __gh_contract_spec.ContractTypeKind.Option,
            option_inner: {
              v: __gh_contract_spec.ContractTypeKind.Named,
              named: {
                name: {
                  crate_name: __gh_s("prediction-market-batch"),
                  major: __gh_s("0.1"),
                  module_path: __gh_s("prediction_market_batch::engine"),
                  declared: __gh_s("Clearing"),
                },
                args: [],
              },
            },
          },
          effect: null,
        },
        {
          name: __gh_s("config"),
          args: [],
          return_type: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("prediction-market-batch"),
                major: __gh_s("0.1"),
                module_path: __gh_s("prediction_market_batch::market"),
                declared: __gh_s("Config"),
              },
              args: [],
            },
          },
          effect: null,
        },
        {
          name: __gh_s("current_batch"),
          args: [],
          return_type: {
            v: __gh_contract_spec.ContractTypeKind.Option,
            option_inner: { v: __gh_contract_spec.ContractTypeKind.I64 },
          },
          effect: null,
        },
        {
          name: __gh_s("depth"),
          args: [
            {
              name: __gh_s("batch"),
              ty: { v: __gh_contract_spec.ContractTypeKind.I64 },
            },
            {
              name: __gh_s("side"),
              ty: {
                v: __gh_contract_spec.ContractTypeKind.Named,
                named: {
                  name: {
                    crate_name: __gh_s("prediction-market-batch"),
                    major: __gh_s("0.1"),
                    module_path: __gh_s("prediction_market_batch::engine"),
                    declared: __gh_s("Side"),
                  },
                  args: [],
                },
              },
            },
            {
              name: __gh_s("limit"),
              ty: { v: __gh_contract_spec.ContractTypeKind.U32 },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.I128 },
          effect: null,
        },
        {
          name: __gh_s("initialize"),
          args: [
            {
              name: __gh_s("cfg"),
              ty: {
                v: __gh_contract_spec.ContractTypeKind.Named,
                named: {
                  name: {
                    crate_name: __gh_s("prediction-market-batch"),
                    major: __gh_s("0.1"),
                    module_path: __gh_s("prediction_market_batch::market"),
                    declared: __gh_s("Config"),
                  },
                  args: [],
                },
              },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Void },
          effect: null,
        },
        {
          name: __gh_s("order"),
          args: [
            {
              name: __gh_s("id"),
              ty: {
                v: __gh_contract_spec.ContractTypeKind.Array,
                array: {
                  element: { v: __gh_contract_spec.ContractTypeKind.U8 },
                  len: 32n,
                },
              },
            },
          ],
          return_type: {
            v: __gh_contract_spec.ContractTypeKind.Option,
            option_inner: {
              v: __gh_contract_spec.ContractTypeKind.Named,
              named: {
                name: {
                  crate_name: __gh_s("prediction-market-batch"),
                  major: __gh_s("0.1"),
                  module_path: __gh_s("prediction_market_batch::market"),
                  declared: __gh_s("Order"),
                },
                args: [],
              },
            },
          },
          effect: null,
        },
        {
          name: __gh_s("outcome"),
          args: [],
          return_type: {
            v: __gh_contract_spec.ContractTypeKind.Option,
            option_inner: {
              v: __gh_contract_spec.ContractTypeKind.Named,
              named: {
                name: {
                  crate_name: __gh_s("prediction-market-batch"),
                  major: __gh_s("0.1"),
                  module_path: __gh_s("prediction_market_batch::market"),
                  declared: __gh_s("Outcome"),
                },
                args: [],
              },
            },
          },
          effect: null,
        },
        {
          name: __gh_s("redeem"),
          args: [],
          return_type: { v: __gh_contract_spec.ContractTypeKind.I128 },
          effect: null,
        },
        {
          name: __gh_s("resolve"),
          args: [
            {
              name: __gh_s("outcome"),
              ty: {
                v: __gh_contract_spec.ContractTypeKind.Named,
                named: {
                  name: {
                    crate_name: __gh_s("prediction-market-batch"),
                    major: __gh_s("0.1"),
                    module_path: __gh_s("prediction_market_batch::market"),
                    declared: __gh_s("Outcome"),
                  },
                  args: [],
                },
              },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Void },
          effect: null,
        },
        {
          name: __gh_s("settle"),
          args: [
            {
              name: __gh_s("id"),
              ty: {
                v: __gh_contract_spec.ContractTypeKind.Array,
                array: {
                  element: { v: __gh_contract_spec.ContractTypeKind.U8 },
                  len: 32n,
                },
              },
            },
          ],
          return_type: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("prediction-market-batch"),
                major: __gh_s("0.1"),
                module_path: __gh_s("prediction_market_batch::engine"),
                declared: __gh_s("Settlement"),
              },
              args: [],
            },
          },
          effect: null,
        },
        {
          name: __gh_s("start"),
          args: [],
          return_type: { v: __gh_contract_spec.ContractTypeKind.I64 },
          effect: null,
        },
        {
          name: __gh_s("submit"),
          args: [
            {
              name: __gh_s("expected_batch"),
              ty: { v: __gh_contract_spec.ContractTypeKind.I64 },
            },
            {
              name: __gh_s("side"),
              ty: {
                v: __gh_contract_spec.ContractTypeKind.Named,
                named: {
                  name: {
                    crate_name: __gh_s("prediction-market-batch"),
                    major: __gh_s("0.1"),
                    module_path: __gh_s("prediction_market_batch::engine"),
                    declared: __gh_s("Side"),
                  },
                  args: [],
                },
              },
            },
            {
              name: __gh_s("limit"),
              ty: { v: __gh_contract_spec.ContractTypeKind.U32 },
            },
            {
              name: __gh_s("quantity"),
              ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
            },
          ],
          return_type: {
            v: __gh_contract_spec.ContractTypeKind.Array,
            array: {
              element: { v: __gh_contract_spec.ContractTypeKind.U8 },
              len: 32n,
            },
          },
          effect: null,
        },
      ],
    },
  ],
  type_defs: [
    {
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefStruct,
      struct_def: {
        name: {
          crate_name: __gh_s("prediction-market-batch"),
          major: __gh_s("0.1"),
          module_path: __gh_s("prediction_market_batch::engine"),
          declared: __gh_s("Boundary"),
        },
        type_params: [],
        fields: [
          {
            name: __gh_s("side"),
            ty: {
              v: __gh_contract_spec.ContractTypeKind.Named,
              named: {
                name: {
                  crate_name: __gh_s("prediction-market-batch"),
                  major: __gh_s("0.1"),
                  module_path: __gh_s("prediction_market_batch::engine"),
                  declared: __gh_s("Side"),
                },
                args: [],
              },
            },
          },
          {
            name: __gh_s("available"),
            ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
          },
          {
            name: __gh_s("requested"),
            ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
          },
        ],
      },
    },
    {
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefStruct,
      struct_def: {
        name: {
          crate_name: __gh_s("prediction-market-batch"),
          major: __gh_s("0.1"),
          module_path: __gh_s("prediction_market_batch::engine"),
          declared: __gh_s("Clearing"),
        },
        type_params: [],
        fields: [
          {
            name: __gh_s("pairs"),
            ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
          },
          {
            name: __gh_s("yes_price"),
            ty: {
              v: __gh_contract_spec.ContractTypeKind.Option,
              option_inner: { v: __gh_contract_spec.ContractTypeKind.U32 },
            },
          },
          {
            name: __gh_s("boundary"),
            ty: {
              v: __gh_contract_spec.ContractTypeKind.Option,
              option_inner: {
                v: __gh_contract_spec.ContractTypeKind.Named,
                named: {
                  name: {
                    crate_name: __gh_s("prediction-market-batch"),
                    major: __gh_s("0.1"),
                    module_path: __gh_s("prediction_market_batch::engine"),
                    declared: __gh_s("Boundary"),
                  },
                  args: [],
                },
              },
            },
          },
        ],
      },
    },
    {
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefStruct,
      struct_def: {
        name: {
          crate_name: __gh_s("prediction-market-batch"),
          major: __gh_s("0.1"),
          module_path: __gh_s("prediction_market_batch::engine"),
          declared: __gh_s("Settlement"),
        },
        type_params: [],
        fields: [
          {
            name: __gh_s("numerator"),
            ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
          },
          {
            name: __gh_s("denominator"),
            ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
          },
          {
            name: __gh_s("refund"),
            ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
          },
          {
            name: __gh_s("win"),
            ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
          },
          {
            name: __gh_s("void"),
            ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
          },
        ],
      },
    },
    {
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefEnum,
      enum_def: {
        name: {
          crate_name: __gh_s("prediction-market-batch"),
          major: __gh_s("0.1"),
          module_path: __gh_s("prediction_market_batch::engine"),
          declared: __gh_s("Side"),
        },
        variants: [
          { name: __gh_s("Yes"), value: 1n },
          { name: __gh_s("No"), value: 2n },
        ],
      },
    },
    {
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefStruct,
      struct_def: {
        name: {
          crate_name: __gh_s("prediction-market-batch"),
          major: __gh_s("0.1"),
          module_path: __gh_s("prediction_market_batch::market"),
          declared: __gh_s("Config"),
        },
        type_params: [],
        fields: [
          {
            name: __gh_s("question"),
            ty: {
              v: __gh_contract_spec.ContractTypeKind.String,
              max_len: 768n,
            },
          },
          {
            name: __gh_s("collateral"),
            ty: { v: __gh_contract_spec.ContractTypeKind.Address },
          },
          {
            name: __gh_s("resolver"),
            ty: { v: __gh_contract_spec.ContractTypeKind.Address },
          },
          {
            name: __gh_s("window_len"),
            ty: { v: __gh_contract_spec.ContractTypeKind.I64 },
          },
          {
            name: __gh_s("close"),
            ty: { v: __gh_contract_spec.ContractTypeKind.I64 },
          },
          {
            name: __gh_s("deadline"),
            ty: { v: __gh_contract_spec.ContractTypeKind.I64 },
          },
        ],
      },
    },
    {
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefEnum,
      enum_def: {
        name: {
          crate_name: __gh_s("prediction-market-batch"),
          major: __gh_s("0.1"),
          module_path: __gh_s("prediction_market_batch::market"),
          declared: __gh_s("Error"),
        },
        variants: [
          { name: __gh_s("AlreadyInitialized"), value: 1n },
          { name: __gh_s("InvalidConfig"), value: 2n },
          { name: __gh_s("InvalidPrice"), value: 3n },
          { name: __gh_s("InvalidSize"), value: 4n },
          { name: __gh_s("WrongBatch"), value: 5n },
          { name: __gh_s("EmptyBatch"), value: 6n },
          { name: __gh_s("AlreadyCleared"), value: 7n },
          { name: __gh_s("NotCleared"), value: 8n },
          { name: __gh_s("UnknownOrder"), value: 9n },
          { name: __gh_s("Unauthorized"), value: 10n },
          { name: __gh_s("NotClosed"), value: 11n },
          { name: __gh_s("AlreadyResolved"), value: 12n },
          { name: __gh_s("Unresolved"), value: 13n },
          { name: __gh_s("NothingToRedeem"), value: 14n },
        ],
      },
    },
    {
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefStruct,
      struct_def: {
        name: {
          crate_name: __gh_s("prediction-market-batch"),
          major: __gh_s("0.1"),
          module_path: __gh_s("prediction_market_batch::market"),
          declared: __gh_s("Order"),
        },
        type_params: [],
        fields: [
          {
            name: __gh_s("owner"),
            ty: { v: __gh_contract_spec.ContractTypeKind.Address },
          },
          {
            name: __gh_s("batch"),
            ty: { v: __gh_contract_spec.ContractTypeKind.I64 },
          },
          {
            name: __gh_s("side"),
            ty: {
              v: __gh_contract_spec.ContractTypeKind.Named,
              named: {
                name: {
                  crate_name: __gh_s("prediction-market-batch"),
                  major: __gh_s("0.1"),
                  module_path: __gh_s("prediction_market_batch::engine"),
                  declared: __gh_s("Side"),
                },
                args: [],
              },
            },
          },
          {
            name: __gh_s("limit"),
            ty: { v: __gh_contract_spec.ContractTypeKind.U32 },
          },
          {
            name: __gh_s("quantity"),
            ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
          },
        ],
      },
    },
    {
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefEnum,
      enum_def: {
        name: {
          crate_name: __gh_s("prediction-market-batch"),
          major: __gh_s("0.1"),
          module_path: __gh_s("prediction_market_batch::market"),
          declared: __gh_s("Outcome"),
        },
        variants: [
          { name: __gh_s("Yes"), value: 1n },
          { name: __gh_s("No"), value: 2n },
          { name: __gh_s("Void"), value: 3n },
        ],
      },
    },
    {
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefEnum,
      enum_def: {
        name: {
          crate_name: __gh_s("thruput-erc20-if"),
          major: __gh_s("0.1"),
          module_path: __gh_s("thruput_erc20_if::error"),
          declared: __gh_s("ERC20Error"),
        },
        variants: [
          { name: __gh_s("AlreadyInitialized"), value: 1n },
          { name: __gh_s("MustBeContractOwner"), value: 2n },
          { name: __gh_s("TooLarge"), value: 3n },
          { name: __gh_s("BalanceNotZero"), value: 4n },
          { name: __gh_s("NegativeAmount"), value: 5n },
          { name: __gh_s("Internal"), value: 100n },
        ],
      },
    },
  ],
  events: [
    {
      name: {
        crate_name: __gh_s("prediction-market-batch"),
        major: __gh_s("0.1"),
        module_path: __gh_s("prediction_market_batch::market"),
        declared: __gh_s("Cancelled"),
      },
      signature: __gh_protocol.topic(
        __gh_protocol_utils.fromHex(
          "f048612b159f5c4fba2de5db470cb424f60ce86576fb3a572c10d93c5ea29538",
        ),
      ),
      topics: [
        {
          name: __gh_s("id"),
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Array,
            array: {
              element: { v: __gh_contract_spec.ContractTypeKind.U8 },
              len: 32n,
            },
          },
        },
      ],
      fields: [
        {
          name: __gh_s("refund"),
          ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
        },
      ],
    },
    {
      name: {
        crate_name: __gh_s("prediction-market-batch"),
        major: __gh_s("0.1"),
        module_path: __gh_s("prediction_market_batch::market"),
        declared: __gh_s("Cleared"),
      },
      signature: __gh_protocol.topic(
        __gh_protocol_utils.fromHex(
          "7370433fe5ab90d04351d95234ee2bad8bfda2ffdf9452e992118be4bfe69972",
        ),
      ),
      topics: [
        {
          name: __gh_s("batch"),
          ty: { v: __gh_contract_spec.ContractTypeKind.I64 },
        },
      ],
      fields: [
        {
          name: __gh_s("clearing"),
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("prediction-market-batch"),
                major: __gh_s("0.1"),
                module_path: __gh_s("prediction_market_batch::engine"),
                declared: __gh_s("Clearing"),
              },
              args: [],
            },
          },
        },
      ],
    },
    {
      name: {
        crate_name: __gh_s("prediction-market-batch"),
        major: __gh_s("0.1"),
        module_path: __gh_s("prediction_market_batch::market"),
        declared: __gh_s("Redeemed"),
      },
      signature: __gh_protocol.topic(
        __gh_protocol_utils.fromHex(
          "7f70d077b76a59cc84fc80318bcb9534ca9113a156d6c983deccbd563eefbffe",
        ),
      ),
      topics: [
        {
          name: __gh_s("owner"),
          ty: { v: __gh_contract_spec.ContractTypeKind.Address },
        },
      ],
      fields: [
        {
          name: __gh_s("outcome"),
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("prediction-market-batch"),
                major: __gh_s("0.1"),
                module_path: __gh_s("prediction_market_batch::market"),
                declared: __gh_s("Outcome"),
              },
              args: [],
            },
          },
        },
        {
          name: __gh_s("payout"),
          ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
        },
      ],
    },
    {
      name: {
        crate_name: __gh_s("prediction-market-batch"),
        major: __gh_s("0.1"),
        module_path: __gh_s("prediction_market_batch::market"),
        declared: __gh_s("Resolved"),
      },
      signature: __gh_protocol.topic(
        __gh_protocol_utils.fromHex(
          "a7530b424d37a572e8a008a7de7654c4e47f5d6de151ee8ac1d6404f28234616",
        ),
      ),
      topics: [],
      fields: [
        {
          name: __gh_s("outcome"),
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("prediction-market-batch"),
                major: __gh_s("0.1"),
                module_path: __gh_s("prediction_market_batch::market"),
                declared: __gh_s("Outcome"),
              },
              args: [],
            },
          },
        },
      ],
    },
    {
      name: {
        crate_name: __gh_s("prediction-market-batch"),
        major: __gh_s("0.1"),
        module_path: __gh_s("prediction_market_batch::market"),
        declared: __gh_s("Settled"),
      },
      signature: __gh_protocol.topic(
        __gh_protocol_utils.fromHex(
          "a5ebd952da1799a604c6b037ea8d8e8399dfd79ceb14bbf1bb8027a8faedf150",
        ),
      ),
      topics: [
        {
          name: __gh_s("id"),
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Array,
            array: {
              element: { v: __gh_contract_spec.ContractTypeKind.U8 },
              len: 32n,
            },
          },
        },
      ],
      fields: [
        {
          name: __gh_s("owner"),
          ty: { v: __gh_contract_spec.ContractTypeKind.Address },
        },
        {
          name: __gh_s("settlement"),
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("prediction-market-batch"),
                major: __gh_s("0.1"),
                module_path: __gh_s("prediction_market_batch::engine"),
                declared: __gh_s("Settlement"),
              },
              args: [],
            },
          },
        },
      ],
    },
    {
      name: {
        crate_name: __gh_s("prediction-market-batch"),
        major: __gh_s("0.1"),
        module_path: __gh_s("prediction_market_batch::market"),
        declared: __gh_s("Submitted"),
      },
      signature: __gh_protocol.topic(
        __gh_protocol_utils.fromHex(
          "cb317717f3f7d38248f61ea4bad28c22a8797c7732bc1fa56d7842bd57231976",
        ),
      ),
      topics: [
        {
          name: __gh_s("id"),
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Array,
            array: {
              element: { v: __gh_contract_spec.ContractTypeKind.U8 },
              len: 32n,
            },
          },
        },
      ],
      fields: [
        {
          name: __gh_s("order"),
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("prediction-market-batch"),
                major: __gh_s("0.1"),
                module_path: __gh_s("prediction_market_batch::market"),
                declared: __gh_s("Order"),
              },
              args: [],
            },
          },
        },
      ],
    },
  ],
};

const __gh_codecs = __gh_client_contract.createContractCodecContext(
  spec.type_defs,
);

export const BatchMarket = {
  v0_1: {
    cancel: __gh_client_contract.defineContractMethod<
      BatchMarket.v0_1.CancelArgs,
      BatchMarket.v0_1.CancelResult,
      BatchMarket.v0_1.DeclaredException
    >({
      interfaceName: "BatchMarket",
      interfaceVersion: "0.1.0",
      abiName: "cancel",
      publicName: "cancel",
      entrypoint: __gh_entrypoints.BatchMarket.v0_1.cancel,
      effect: spec.interfaces[0]!.methods[0]!.effect,
      args: [
        {
          abiName: "id",
          publicName: "id",
          type: spec.interfaces[0]!.methods[0]!.args[0]!.ty,
        },
      ],
      returnType: spec.interfaces[0]!.methods[0]!.return_type,
      throws: [
        {
          selector: 0x6ee013fca3c838e4n,
          name: "Error",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
        {
          selector: 0xf63c8b1f5e7e2fe0n,
          name: "ERC20Error",
          type: spec.interfaces[0]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    claim: __gh_client_contract.defineContractMethod<
      BatchMarket.v0_1.ClaimArgs,
      BatchMarket.v0_1.ClaimResult,
      BatchMarket.v0_1.DeclaredException
    >({
      interfaceName: "BatchMarket",
      interfaceVersion: "0.1.0",
      abiName: "claim",
      publicName: "claim",
      entrypoint: __gh_entrypoints.BatchMarket.v0_1.claim,
      effect: spec.interfaces[0]!.methods[1]!.effect,
      args: [
        {
          abiName: "owner",
          publicName: "owner",
          type: spec.interfaces[0]!.methods[1]!.args[0]!.ty,
        },
        {
          abiName: "outcome",
          publicName: "outcome",
          type: spec.interfaces[0]!.methods[1]!.args[1]!.ty,
        },
      ],
      returnType: spec.interfaces[0]!.methods[1]!.return_type,
      throws: [
        {
          selector: 0x6ee013fca3c838e4n,
          name: "Error",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
        {
          selector: 0xf63c8b1f5e7e2fe0n,
          name: "ERC20Error",
          type: spec.interfaces[0]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    clear: __gh_client_contract.defineContractMethod<
      BatchMarket.v0_1.ClearArgs,
      BatchMarket.v0_1.ClearResult,
      BatchMarket.v0_1.DeclaredException
    >({
      interfaceName: "BatchMarket",
      interfaceVersion: "0.1.0",
      abiName: "clear",
      publicName: "clear",
      entrypoint: __gh_entrypoints.BatchMarket.v0_1.clear,
      effect: spec.interfaces[0]!.methods[2]!.effect,
      args: [
        {
          abiName: "batch",
          publicName: "batch",
          type: spec.interfaces[0]!.methods[2]!.args[0]!.ty,
        },
      ],
      returnType: spec.interfaces[0]!.methods[2]!.return_type,
      throws: [
        {
          selector: 0x6ee013fca3c838e4n,
          name: "Error",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
        {
          selector: 0xf63c8b1f5e7e2fe0n,
          name: "ERC20Error",
          type: spec.interfaces[0]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    clearing: __gh_client_contract.defineContractMethod<
      BatchMarket.v0_1.ClearingArgs,
      BatchMarket.v0_1.ClearingResult,
      BatchMarket.v0_1.DeclaredException
    >({
      interfaceName: "BatchMarket",
      interfaceVersion: "0.1.0",
      abiName: "clearing",
      publicName: "clearing",
      entrypoint: __gh_entrypoints.BatchMarket.v0_1.clearing,
      effect: spec.interfaces[0]!.methods[3]!.effect,
      args: [
        {
          abiName: "batch",
          publicName: "batch",
          type: spec.interfaces[0]!.methods[3]!.args[0]!.ty,
        },
      ],
      returnType: spec.interfaces[0]!.methods[3]!.return_type,
      throws: [
        {
          selector: 0x6ee013fca3c838e4n,
          name: "Error",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
        {
          selector: 0xf63c8b1f5e7e2fe0n,
          name: "ERC20Error",
          type: spec.interfaces[0]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    config: __gh_client_contract.defineContractMethod<
      BatchMarket.v0_1.ConfigArgs,
      BatchMarket.v0_1.ConfigResult,
      BatchMarket.v0_1.DeclaredException
    >({
      interfaceName: "BatchMarket",
      interfaceVersion: "0.1.0",
      abiName: "config",
      publicName: "config",
      entrypoint: __gh_entrypoints.BatchMarket.v0_1.config,
      effect: spec.interfaces[0]!.methods[4]!.effect,
      args: [],
      returnType: spec.interfaces[0]!.methods[4]!.return_type,
      throws: [
        {
          selector: 0x6ee013fca3c838e4n,
          name: "Error",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
        {
          selector: 0xf63c8b1f5e7e2fe0n,
          name: "ERC20Error",
          type: spec.interfaces[0]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    currentBatch: __gh_client_contract.defineContractMethod<
      BatchMarket.v0_1.CurrentBatchArgs,
      BatchMarket.v0_1.CurrentBatchResult,
      BatchMarket.v0_1.DeclaredException
    >({
      interfaceName: "BatchMarket",
      interfaceVersion: "0.1.0",
      abiName: "current_batch",
      publicName: "currentBatch",
      entrypoint: __gh_entrypoints.BatchMarket.v0_1.currentBatch,
      effect: spec.interfaces[0]!.methods[5]!.effect,
      args: [],
      returnType: spec.interfaces[0]!.methods[5]!.return_type,
      throws: [
        {
          selector: 0x6ee013fca3c838e4n,
          name: "Error",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
        {
          selector: 0xf63c8b1f5e7e2fe0n,
          name: "ERC20Error",
          type: spec.interfaces[0]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    depth: __gh_client_contract.defineContractMethod<
      BatchMarket.v0_1.DepthArgs,
      BatchMarket.v0_1.DepthResult,
      BatchMarket.v0_1.DeclaredException
    >({
      interfaceName: "BatchMarket",
      interfaceVersion: "0.1.0",
      abiName: "depth",
      publicName: "depth",
      entrypoint: __gh_entrypoints.BatchMarket.v0_1.depth,
      effect: spec.interfaces[0]!.methods[6]!.effect,
      args: [
        {
          abiName: "batch",
          publicName: "batch",
          type: spec.interfaces[0]!.methods[6]!.args[0]!.ty,
        },
        {
          abiName: "side",
          publicName: "side",
          type: spec.interfaces[0]!.methods[6]!.args[1]!.ty,
        },
        {
          abiName: "limit",
          publicName: "limit",
          type: spec.interfaces[0]!.methods[6]!.args[2]!.ty,
        },
      ],
      returnType: spec.interfaces[0]!.methods[6]!.return_type,
      throws: [
        {
          selector: 0x6ee013fca3c838e4n,
          name: "Error",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
        {
          selector: 0xf63c8b1f5e7e2fe0n,
          name: "ERC20Error",
          type: spec.interfaces[0]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    initialize: __gh_client_contract.defineContractMethod<
      BatchMarket.v0_1.InitializeArgs,
      BatchMarket.v0_1.InitializeResult,
      BatchMarket.v0_1.DeclaredException
    >({
      interfaceName: "BatchMarket",
      interfaceVersion: "0.1.0",
      abiName: "initialize",
      publicName: "initialize",
      entrypoint: __gh_entrypoints.BatchMarket.v0_1.initialize,
      effect: spec.interfaces[0]!.methods[7]!.effect,
      args: [
        {
          abiName: "cfg",
          publicName: "cfg",
          type: spec.interfaces[0]!.methods[7]!.args[0]!.ty,
        },
      ],
      returnType: spec.interfaces[0]!.methods[7]!.return_type,
      throws: [
        {
          selector: 0x6ee013fca3c838e4n,
          name: "Error",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
        {
          selector: 0xf63c8b1f5e7e2fe0n,
          name: "ERC20Error",
          type: spec.interfaces[0]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    order: __gh_client_contract.defineContractMethod<
      BatchMarket.v0_1.OrderArgs,
      BatchMarket.v0_1.OrderResult,
      BatchMarket.v0_1.DeclaredException
    >({
      interfaceName: "BatchMarket",
      interfaceVersion: "0.1.0",
      abiName: "order",
      publicName: "order",
      entrypoint: __gh_entrypoints.BatchMarket.v0_1.order,
      effect: spec.interfaces[0]!.methods[8]!.effect,
      args: [
        {
          abiName: "id",
          publicName: "id",
          type: spec.interfaces[0]!.methods[8]!.args[0]!.ty,
        },
      ],
      returnType: spec.interfaces[0]!.methods[8]!.return_type,
      throws: [
        {
          selector: 0x6ee013fca3c838e4n,
          name: "Error",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
        {
          selector: 0xf63c8b1f5e7e2fe0n,
          name: "ERC20Error",
          type: spec.interfaces[0]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    outcome: __gh_client_contract.defineContractMethod<
      BatchMarket.v0_1.OutcomeArgs,
      BatchMarket.v0_1.OutcomeResult,
      BatchMarket.v0_1.DeclaredException
    >({
      interfaceName: "BatchMarket",
      interfaceVersion: "0.1.0",
      abiName: "outcome",
      publicName: "outcome",
      entrypoint: __gh_entrypoints.BatchMarket.v0_1.outcome,
      effect: spec.interfaces[0]!.methods[9]!.effect,
      args: [],
      returnType: spec.interfaces[0]!.methods[9]!.return_type,
      throws: [
        {
          selector: 0x6ee013fca3c838e4n,
          name: "Error",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
        {
          selector: 0xf63c8b1f5e7e2fe0n,
          name: "ERC20Error",
          type: spec.interfaces[0]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    redeem: __gh_client_contract.defineContractMethod<
      BatchMarket.v0_1.RedeemArgs,
      BatchMarket.v0_1.RedeemResult,
      BatchMarket.v0_1.DeclaredException
    >({
      interfaceName: "BatchMarket",
      interfaceVersion: "0.1.0",
      abiName: "redeem",
      publicName: "redeem",
      entrypoint: __gh_entrypoints.BatchMarket.v0_1.redeem,
      effect: spec.interfaces[0]!.methods[10]!.effect,
      args: [],
      returnType: spec.interfaces[0]!.methods[10]!.return_type,
      throws: [
        {
          selector: 0x6ee013fca3c838e4n,
          name: "Error",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
        {
          selector: 0xf63c8b1f5e7e2fe0n,
          name: "ERC20Error",
          type: spec.interfaces[0]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    resolve: __gh_client_contract.defineContractMethod<
      BatchMarket.v0_1.ResolveArgs,
      BatchMarket.v0_1.ResolveResult,
      BatchMarket.v0_1.DeclaredException
    >({
      interfaceName: "BatchMarket",
      interfaceVersion: "0.1.0",
      abiName: "resolve",
      publicName: "resolve",
      entrypoint: __gh_entrypoints.BatchMarket.v0_1.resolve,
      effect: spec.interfaces[0]!.methods[11]!.effect,
      args: [
        {
          abiName: "outcome",
          publicName: "outcome",
          type: spec.interfaces[0]!.methods[11]!.args[0]!.ty,
        },
      ],
      returnType: spec.interfaces[0]!.methods[11]!.return_type,
      throws: [
        {
          selector: 0x6ee013fca3c838e4n,
          name: "Error",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
        {
          selector: 0xf63c8b1f5e7e2fe0n,
          name: "ERC20Error",
          type: spec.interfaces[0]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    settle: __gh_client_contract.defineContractMethod<
      BatchMarket.v0_1.SettleArgs,
      BatchMarket.v0_1.SettleResult,
      BatchMarket.v0_1.DeclaredException
    >({
      interfaceName: "BatchMarket",
      interfaceVersion: "0.1.0",
      abiName: "settle",
      publicName: "settle",
      entrypoint: __gh_entrypoints.BatchMarket.v0_1.settle,
      effect: spec.interfaces[0]!.methods[12]!.effect,
      args: [
        {
          abiName: "id",
          publicName: "id",
          type: spec.interfaces[0]!.methods[12]!.args[0]!.ty,
        },
      ],
      returnType: spec.interfaces[0]!.methods[12]!.return_type,
      throws: [
        {
          selector: 0x6ee013fca3c838e4n,
          name: "Error",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
        {
          selector: 0xf63c8b1f5e7e2fe0n,
          name: "ERC20Error",
          type: spec.interfaces[0]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    start: __gh_client_contract.defineContractMethod<
      BatchMarket.v0_1.StartArgs,
      BatchMarket.v0_1.StartResult,
      BatchMarket.v0_1.DeclaredException
    >({
      interfaceName: "BatchMarket",
      interfaceVersion: "0.1.0",
      abiName: "start",
      publicName: "start",
      entrypoint: __gh_entrypoints.BatchMarket.v0_1.start,
      effect: spec.interfaces[0]!.methods[13]!.effect,
      args: [],
      returnType: spec.interfaces[0]!.methods[13]!.return_type,
      throws: [
        {
          selector: 0x6ee013fca3c838e4n,
          name: "Error",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
        {
          selector: 0xf63c8b1f5e7e2fe0n,
          name: "ERC20Error",
          type: spec.interfaces[0]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    submit: __gh_client_contract.defineContractMethod<
      BatchMarket.v0_1.SubmitArgs,
      BatchMarket.v0_1.SubmitResult,
      BatchMarket.v0_1.DeclaredException
    >({
      interfaceName: "BatchMarket",
      interfaceVersion: "0.1.0",
      abiName: "submit",
      publicName: "submit",
      entrypoint: __gh_entrypoints.BatchMarket.v0_1.submit,
      effect: spec.interfaces[0]!.methods[14]!.effect,
      args: [
        {
          abiName: "expected_batch",
          publicName: "expectedBatch",
          type: spec.interfaces[0]!.methods[14]!.args[0]!.ty,
        },
        {
          abiName: "side",
          publicName: "side",
          type: spec.interfaces[0]!.methods[14]!.args[1]!.ty,
        },
        {
          abiName: "limit",
          publicName: "limit",
          type: spec.interfaces[0]!.methods[14]!.args[2]!.ty,
        },
        {
          abiName: "quantity",
          publicName: "quantity",
          type: spec.interfaces[0]!.methods[14]!.args[3]!.ty,
        },
      ],
      returnType: spec.interfaces[0]!.methods[14]!.return_type,
      throws: [
        {
          selector: 0x6ee013fca3c838e4n,
          name: "Error",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
        {
          selector: 0xf63c8b1f5e7e2fe0n,
          name: "ERC20Error",
          type: spec.interfaces[0]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
  },
} as const;

export const prediction_market_batch = {
  v0_1: {
    engine: {
      Side: {
        Yes: 1n,
        No: 2n,
      },
    },
    market: {
      Cancelled: __gh_client_contract.defineContractEvent<
        "Cancelled",
        prediction_market_batch.v0_1.market.Cancelled["topics"],
        prediction_market_batch.v0_1.market.Cancelled["fields"],
        prediction_market_batch.v0_1.market.CancelledFilter
      >({
        name: "Cancelled",
        signature: spec.events[0]!.signature,
        topics: [
          {
            name: "id",
            type: spec.events[0]!.topics[0]!.ty,
            representation: "fixedBytes32",
          },
        ],
        fields: [{ name: "refund", type: spec.events[0]!.fields[0]!.ty }],
        codecs: __gh_codecs,
      }),
      Cleared: __gh_client_contract.defineContractEvent<
        "Cleared",
        prediction_market_batch.v0_1.market.Cleared["topics"],
        prediction_market_batch.v0_1.market.Cleared["fields"],
        prediction_market_batch.v0_1.market.ClearedFilter
      >({
        name: "Cleared",
        signature: spec.events[1]!.signature,
        topics: [
          {
            name: "batch",
            type: spec.events[1]!.topics[0]!.ty,
            representation: "i64",
          },
        ],
        fields: [{ name: "clearing", type: spec.events[1]!.fields[0]!.ty }],
        codecs: __gh_codecs,
      }),
      Error: {
        AlreadyInitialized: 1n,
        InvalidConfig: 2n,
        InvalidPrice: 3n,
        InvalidSize: 4n,
        WrongBatch: 5n,
        EmptyBatch: 6n,
        AlreadyCleared: 7n,
        NotCleared: 8n,
        UnknownOrder: 9n,
        Unauthorized: 10n,
        NotClosed: 11n,
        AlreadyResolved: 12n,
        Unresolved: 13n,
        NothingToRedeem: 14n,
      },
      Outcome: {
        Yes: 1n,
        No: 2n,
        Void: 3n,
      },
      Redeemed: __gh_client_contract.defineContractEvent<
        "Redeemed",
        prediction_market_batch.v0_1.market.Redeemed["topics"],
        prediction_market_batch.v0_1.market.Redeemed["fields"],
        prediction_market_batch.v0_1.market.RedeemedFilter
      >({
        name: "Redeemed",
        signature: spec.events[2]!.signature,
        topics: [
          {
            name: "owner",
            type: spec.events[2]!.topics[0]!.ty,
            representation: "address",
          },
        ],
        fields: [
          { name: "outcome", type: spec.events[2]!.fields[0]!.ty },
          { name: "payout", type: spec.events[2]!.fields[1]!.ty },
        ],
        codecs: __gh_codecs,
      }),
      Resolved: __gh_client_contract.defineContractEvent<
        "Resolved",
        prediction_market_batch.v0_1.market.Resolved["topics"],
        prediction_market_batch.v0_1.market.Resolved["fields"],
        prediction_market_batch.v0_1.market.ResolvedFilter
      >({
        name: "Resolved",
        signature: spec.events[3]!.signature,
        topics: [],
        fields: [{ name: "outcome", type: spec.events[3]!.fields[0]!.ty }],
        codecs: __gh_codecs,
      }),
      Settled: __gh_client_contract.defineContractEvent<
        "Settled",
        prediction_market_batch.v0_1.market.Settled["topics"],
        prediction_market_batch.v0_1.market.Settled["fields"],
        prediction_market_batch.v0_1.market.SettledFilter
      >({
        name: "Settled",
        signature: spec.events[4]!.signature,
        topics: [
          {
            name: "id",
            type: spec.events[4]!.topics[0]!.ty,
            representation: "fixedBytes32",
          },
        ],
        fields: [
          { name: "owner", type: spec.events[4]!.fields[0]!.ty },
          { name: "settlement", type: spec.events[4]!.fields[1]!.ty },
        ],
        codecs: __gh_codecs,
      }),
      Submitted: __gh_client_contract.defineContractEvent<
        "Submitted",
        prediction_market_batch.v0_1.market.Submitted["topics"],
        prediction_market_batch.v0_1.market.Submitted["fields"],
        prediction_market_batch.v0_1.market.SubmittedFilter
      >({
        name: "Submitted",
        signature: spec.events[5]!.signature,
        topics: [
          {
            name: "id",
            type: spec.events[5]!.topics[0]!.ty,
            representation: "fixedBytes32",
          },
        ],
        fields: [{ name: "order", type: spec.events[5]!.fields[0]!.ty }],
        codecs: __gh_codecs,
      }),
    },
  },
} as const;

export const thruput_erc20_if = {
  v0_1: {
    error: {
      ERC20Error: {
        AlreadyInitialized: 1n,
        MustBeContractOwner: 2n,
        TooLarge: 3n,
        BalanceNotZero: 4n,
        NegativeAmount: 5n,
        Internal: 100n,
      },
    },
  },
} as const;

export type BatchMarketEvent =
  | prediction_market_batch.v0_1.market.Cancelled
  | prediction_market_batch.v0_1.market.Cleared
  | prediction_market_batch.v0_1.market.Redeemed
  | prediction_market_batch.v0_1.market.Resolved
  | prediction_market_batch.v0_1.market.Settled
  | prediction_market_batch.v0_1.market.Submitted;

export function decodeEvent(__gh_event: {
  topics: globalThis.Uint8Array[];
  data: globalThis.Uint8Array;
}): BatchMarketEvent | null {
  return (
    prediction_market_batch.v0_1.market.Cancelled.decode(__gh_event) ??
    prediction_market_batch.v0_1.market.Cleared.decode(__gh_event) ??
    prediction_market_batch.v0_1.market.Redeemed.decode(__gh_event) ??
    prediction_market_batch.v0_1.market.Resolved.decode(__gh_event) ??
    prediction_market_batch.v0_1.market.Settled.decode(__gh_event) ??
    prediction_market_batch.v0_1.market.Submitted.decode(__gh_event)
  );
}

// The types the namespaces above refer to, under names no declaration can capture.
export namespace __gh_codegen {
  export type prediction_market_batch$v0_1$engine$Boundary =
    prediction_market_batch.v0_1.engine.Boundary;
  export type prediction_market_batch$v0_1$engine$Clearing =
    prediction_market_batch.v0_1.engine.Clearing;
  export type prediction_market_batch$v0_1$engine$Settlement =
    prediction_market_batch.v0_1.engine.Settlement;
  export type prediction_market_batch$v0_1$engine$Side =
    prediction_market_batch.v0_1.engine.Side;
  export type prediction_market_batch$v0_1$market$Config =
    prediction_market_batch.v0_1.market.Config;
  export type prediction_market_batch$v0_1$market$Error =
    prediction_market_batch.v0_1.market.Error;
  export type prediction_market_batch$v0_1$market$Order =
    prediction_market_batch.v0_1.market.Order;
  export type prediction_market_batch$v0_1$market$Outcome =
    prediction_market_batch.v0_1.market.Outcome;
  export type thruput_erc20_if$v0_1$error$ERC20Error =
    thruput_erc20_if.v0_1.error.ERC20Error;
}
