// Generated from token.spec.xdr - ExampleInit interface v0.1.0
// Generated from token.spec.xdr - InterfaceDiscovery interface v0.1.84
// Generated from token.spec.xdr - MetadataInit interface v0.1.0
// Generated from token.spec.xdr - Token interface v0.1.84
// Generated from token.spec.xdr - TokenBurn interface v0.1.84
// Generated from token.spec.xdr - TokenClawback interface v0.1.84
// Generated from token.spec.xdr - TokenMetadata interface v0.1.84
// Generated from token.spec.xdr - TokenMint interface v0.1.84
// Generated from token.spec.xdr - TokenPermit interface v0.1.84
// DO NOT EDIT. Re-run codegen to update.

import * as __gh_protocol from "@thruputchain/protocol";
import * as __gh_protocol_utils from "@thruputchain/protocol/utils";
import * as __gh_contract_spec from "@thruputchain/contract-spec";
import * as __gh_client_contract from "@thruputchain/client/contract";

const __gh_s = __gh_contract_spec.contractSpecString;

const __gh_entrypoints = {
  ExampleInit: {
    v0_1: {
      initialize: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("2d0e7e2920abade6"),
      ),
    },
  },
  InterfaceDiscovery: {
    v0_1: {
      supportsInterface: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("2aa0303d673785d7"),
      ),
      supportsInterfaces: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("be365017a29548c0"),
      ),
    },
  },
  MetadataInit: {
    v0_1: {
      initialize: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("687172525d592a00"),
      ),
    },
  },
  Token: {
    v0_1: {
      adjustAllowance: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("3066d23ae7a65f05"),
      ),
      allowance: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("61ab50f4734b4331"),
      ),
      deleteAllowance: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("340f1584c2f74c41"),
      ),
      deleteBalance: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("3324b77ae1f4c645"),
      ),
      getBalance: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("a88ce6b8fd136d12"),
      ),
      getBalanceOf: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("8eb627762bb2cb3f"),
      ),
      totalSupply: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("8134c382da57d1c9"),
      ),
      transfer: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("13b76198c6a52422"),
      ),
      transferFrom: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("8c63b2d4c95e54c3"),
      ),
    },
  },
  TokenBurn: {
    v0_1: {
      burn: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("4ab672be7bdef547"),
      ),
      burnFrom: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("1312892b5770d983"),
      ),
    },
  },
  TokenClawback: {
    v0_1: {
      clawback: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("01cc80e7622fc5aa"),
      ),
    },
  },
  TokenMetadata: {
    v0_1: {
      decimals: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("f3a5886c1544ff92"),
      ),
      name: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("604a9c52e07974f1"),
      ),
      symbol: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("04b33d3c135319d2"),
      ),
    },
  },
  TokenMint: {
    v0_1: {
      mint: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("b904dc33cf483a38"),
      ),
    },
  },
  TokenPermit: {
    v0_1: {
      deleteAllowanceSigned: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("dc0d562c40b3e7bc"),
      ),
      increaseAllowanceSigned: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("4cfd95052276da89"),
      ),
      transferFromSigned: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("197cb7460822f219"),
      ),
    },
  },
} as const;

export namespace thruput_token_controls_if {
  export namespace v0_1 {
    export namespace error {
      export type TokenControlsError = 1n | 2n | 3n | 4n | 5n;
    }

    export namespace events {
      export interface ClawbackEvent extends __gh_client_contract.DecodedContractEvent<
        "ClawbackEvent",
        { from: __gh_protocol.ContractAddress },
        { amount: bigint }
      > {}

      export interface ClawbackEventFilter {
        from?: __gh_client_contract.ContractEventFilterValue<__gh_protocol.ContractAddress>;
      }
    }
  }
}

export namespace thruput_token_if {
  export namespace v0_1 {
    export namespace error {
      export type TokenError = 1n | 2n | 3n | 4n | 5n | 100n;
    }

    export namespace events {
      export interface AllowanceChangeEvent extends __gh_client_contract.DecodedContractEvent<
        "AllowanceChangeEvent",
        {
          owner: __gh_protocol.ContractAddress;
          spender: __gh_protocol.ContractAddress;
        },
        { difference: bigint }
      > {}

      export interface AllowanceChangeEventFilter {
        owner?: __gh_client_contract.ContractEventFilterValue<__gh_protocol.ContractAddress>;
        spender?: __gh_client_contract.ContractEventFilterValue<__gh_protocol.ContractAddress>;
      }

      export interface AllowanceDeleteEvent extends __gh_client_contract.DecodedContractEvent<
        "AllowanceDeleteEvent",
        {
          owner: __gh_protocol.ContractAddress;
          spender: __gh_protocol.ContractAddress;
        },
        { removed: bigint }
      > {}

      export interface AllowanceDeleteEventFilter {
        owner?: __gh_client_contract.ContractEventFilterValue<__gh_protocol.ContractAddress>;
        spender?: __gh_client_contract.ContractEventFilterValue<__gh_protocol.ContractAddress>;
      }

      export interface BurnEvent extends __gh_client_contract.DecodedContractEvent<
        "BurnEvent",
        { from: __gh_protocol.ContractAddress },
        { amount: bigint }
      > {}

      export interface BurnEventFilter {
        from?: __gh_client_contract.ContractEventFilterValue<__gh_protocol.ContractAddress>;
      }

      export interface MintEvent extends __gh_client_contract.DecodedContractEvent<
        "MintEvent",
        { to: __gh_protocol.ContractAddress },
        { amount: bigint }
      > {}

      export interface MintEventFilter {
        to?: __gh_client_contract.ContractEventFilterValue<__gh_protocol.ContractAddress>;
      }

      export interface TransferEvent extends __gh_client_contract.DecodedContractEvent<
        "TransferEvent",
        {
          from: __gh_protocol.ContractAddress;
          to: __gh_protocol.ContractAddress;
        },
        { amount: bigint }
      > {}

      export interface TransferEventFilter {
        from?: __gh_client_contract.ContractEventFilterValue<__gh_protocol.ContractAddress>;
        to?: __gh_client_contract.ContractEventFilterValue<__gh_protocol.ContractAddress>;
      }
    }
  }
}

export namespace thruput_token_permit_if {
  export namespace v0_1 {
    export interface DeleteAllowanceGrant {
      spender: __gh_protocol.ContractAddress;
    }

    export interface PermitGrant {
      spender: __gh_protocol.ContractAddress;
      amount: bigint;
    }

    export namespace error {
      export type TokenPermitError = 1n | 2n;
    }
  }
}

export namespace ExampleInit {
  export namespace v0_1 {
    export interface InitializeArgs {
      administrator: __gh_protocol.ContractAddress;
    }
    export type InitializeResult = void;

    export type DeclaredException = never;
    export type Exception =
      __gh_client_contract.ContractException<DeclaredException>;
  }
}

export namespace InterfaceDiscovery {
  export namespace v0_1 {
    export interface SupportsInterfaceArgs {
      interfaceId: __gh_client_contract.FixedBytes<8>;
    }
    export type SupportsInterfaceResult = boolean;

    export interface SupportsInterfacesArgs {
      interfaceIds: __gh_client_contract.FixedBytes<8>[];
    }
    export type SupportsInterfacesResult = boolean[];

    export type DeclaredException = never;
    export type Exception =
      __gh_client_contract.ContractException<DeclaredException>;
  }
}

export namespace MetadataInit {
  export namespace v0_1 {
    export interface InitializeArgs {
      administrator: __gh_protocol.ContractAddress;
      name: string;
      symbol: string;
      decimals: bigint;
    }
    export type InitializeResult = void;

    export type DeclaredException = never;
    export type Exception =
      __gh_client_contract.ContractException<DeclaredException>;
  }
}

export namespace Token {
  export namespace v0_1 {
    export interface AdjustAllowanceArgs {
      spender: __gh_protocol.ContractAddress;
      difference: bigint;
    }
    export type AdjustAllowanceResult = void;

    export interface AllowanceArgs {
      owner: __gh_protocol.ContractAddress;
      spender: __gh_protocol.ContractAddress;
    }
    export type AllowanceResult = bigint;

    export interface DeleteAllowanceArgs {
      spender: __gh_protocol.ContractAddress;
    }
    export type DeleteAllowanceResult = void;

    export type DeleteBalanceArgs = void;
    export type DeleteBalanceResult = void;

    export type GetBalanceArgs = void;
    export type GetBalanceResult = bigint;

    export interface GetBalanceOfArgs {
      addr: __gh_protocol.ContractAddress;
    }
    export type GetBalanceOfResult = bigint;

    export type TotalSupplyArgs = void;
    export type TotalSupplyResult = bigint;

    export interface TransferArgs {
      receiver: __gh_protocol.ContractAddress;
      amount: bigint;
    }
    export type TransferResult = void;

    export interface TransferFromArgs {
      owner: __gh_protocol.ContractAddress;
      receiver: __gh_protocol.ContractAddress;
      amount: bigint;
    }
    export type TransferFromResult = void;

    export type DeclaredException = {
      kind: "declared";
      name: "TokenError";
      selector: 0x1919b9fd41187557n;
      value: __gh_codegen.thruput_token_if$v0_1$error$TokenError;
    };
    export type Exception =
      __gh_client_contract.ContractException<DeclaredException>;
  }
}

export namespace TokenBurn {
  export namespace v0_1 {
    export interface BurnArgs {
      amount: bigint;
    }
    export type BurnResult = void;

    export interface BurnFromArgs {
      owner: __gh_protocol.ContractAddress;
      amount: bigint;
    }
    export type BurnFromResult = void;

    export type DeclaredException =
      | {
          kind: "declared";
          name: "TokenError";
          selector: 0x1919b9fd41187557n;
          value: __gh_codegen.thruput_token_if$v0_1$error$TokenError;
        }
      | {
          kind: "declared";
          name: "TokenControlsError";
          selector: 0xcd06bed6198be20bn;
          value: __gh_codegen.thruput_token_controls_if$v0_1$error$TokenControlsError;
        };
    export type Exception =
      __gh_client_contract.ContractException<DeclaredException>;
  }
}

export namespace TokenClawback {
  export namespace v0_1 {
    export interface ClawbackArgs {
      from: __gh_protocol.ContractAddress;
      amount: bigint;
    }
    export type ClawbackResult = void;

    export type DeclaredException =
      | {
          kind: "declared";
          name: "TokenError";
          selector: 0x1919b9fd41187557n;
          value: __gh_codegen.thruput_token_if$v0_1$error$TokenError;
        }
      | {
          kind: "declared";
          name: "TokenControlsError";
          selector: 0xcd06bed6198be20bn;
          value: __gh_codegen.thruput_token_controls_if$v0_1$error$TokenControlsError;
        };
    export type Exception =
      __gh_client_contract.ContractException<DeclaredException>;
  }
}

export namespace TokenMetadata {
  export namespace v0_1 {
    export type DecimalsArgs = void;
    export type DecimalsResult = bigint;

    export type NameArgs = void;
    export type NameResult = string;

    export type SymbolArgs = void;
    export type SymbolResult = string;

    export type DeclaredException = never;
    export type Exception =
      __gh_client_contract.ContractException<DeclaredException>;
  }
}

export namespace TokenMint {
  export namespace v0_1 {
    export interface MintArgs {
      receiver: __gh_protocol.ContractAddress;
      amount: bigint;
    }
    export type MintResult = void;

    export type DeclaredException = {
      kind: "declared";
      name: "TokenError";
      selector: 0x1919b9fd41187557n;
      value: __gh_codegen.thruput_token_if$v0_1$error$TokenError;
    };
    export type Exception =
      __gh_client_contract.ContractException<DeclaredException>;
  }
}

export namespace TokenPermit {
  export namespace v0_1 {
    export interface DeleteAllowanceSignedArgs {
      grant: __gh_client_contract.SignedToken<__gh_codegen.thruput_token_permit_if$v0_1$DeleteAllowanceGrant>;
    }
    export type DeleteAllowanceSignedResult = void;

    export interface IncreaseAllowanceSignedArgs {
      grant: __gh_client_contract.SignedToken<__gh_codegen.thruput_token_permit_if$v0_1$PermitGrant>;
    }
    export type IncreaseAllowanceSignedResult = void;

    export interface TransferFromSignedArgs {
      grant: __gh_client_contract.SignedToken<__gh_codegen.thruput_token_permit_if$v0_1$PermitGrant>;
      receiver: __gh_protocol.ContractAddress;
      amount: bigint;
    }
    export type TransferFromSignedResult = void;

    export type DeclaredException =
      | {
          kind: "declared";
          name: "TokenError";
          selector: 0x1919b9fd41187557n;
          value: __gh_codegen.thruput_token_if$v0_1$error$TokenError;
        }
      | {
          kind: "declared";
          name: "TokenPermitError";
          selector: 0x4adae772c406a03fn;
          value: __gh_codegen.thruput_token_permit_if$v0_1$error$TokenPermitError;
        };
    export type Exception =
      __gh_client_contract.ContractException<DeclaredException>;
  }
}

export const spec: __gh_client_contract.ContractSpec = {
  interfaces: [
    {
      name: __gh_s("ExampleInit"),
      vers: __gh_s("0.1.0"),
      throws: [],
      methods: [
        {
          name: __gh_s("initialize"),
          args: [
            {
              name: __gh_s("administrator"),
              ty: { v: __gh_contract_spec.ContractTypeKind.Address },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Void },
          effect: null,
        },
      ],
    },
    {
      name: __gh_s("InterfaceDiscovery"),
      vers: __gh_s("0.1.84"),
      throws: [],
      methods: [
        {
          name: __gh_s("supports_interface"),
          args: [
            {
              name: __gh_s("interface_id"),
              ty: {
                v: __gh_contract_spec.ContractTypeKind.Array,
                array: {
                  element: { v: __gh_contract_spec.ContractTypeKind.U8 },
                  len: 8n,
                },
              },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Bool },
          effect: null,
        },
        {
          name: __gh_s("supports_interfaces"),
          args: [
            {
              name: __gh_s("interface_ids"),
              ty: {
                v: __gh_contract_spec.ContractTypeKind.Vector,
                vector: {
                  element: {
                    v: __gh_contract_spec.ContractTypeKind.Array,
                    array: {
                      element: { v: __gh_contract_spec.ContractTypeKind.U8 },
                      len: 8n,
                    },
                  },
                  max_len: 32n,
                },
              },
            },
          ],
          return_type: {
            v: __gh_contract_spec.ContractTypeKind.Vector,
            vector: {
              element: { v: __gh_contract_spec.ContractTypeKind.Bool },
              max_len: 32n,
            },
          },
          effect: null,
        },
      ],
    },
    {
      name: __gh_s("MetadataInit"),
      vers: __gh_s("0.1.0"),
      throws: [],
      methods: [
        {
          name: __gh_s("initialize"),
          args: [
            {
              name: __gh_s("administrator"),
              ty: { v: __gh_contract_spec.ContractTypeKind.Address },
            },
            {
              name: __gh_s("name"),
              ty: { v: __gh_contract_spec.ContractTypeKind.String },
            },
            {
              name: __gh_s("symbol"),
              ty: { v: __gh_contract_spec.ContractTypeKind.String },
            },
            {
              name: __gh_s("decimals"),
              ty: { v: __gh_contract_spec.ContractTypeKind.U32 },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Void },
          effect: null,
        },
      ],
    },
    {
      name: __gh_s("Token"),
      vers: __gh_s("0.1.84"),
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("thruput-token-if"),
                major: __gh_s("0.1"),
                module_path: __gh_s("thruput_token_if::error"),
                declared: __gh_s("TokenError"),
              },
              args: [],
            },
          },
        },
      ],
      methods: [
        {
          name: __gh_s("adjust_allowance"),
          args: [
            {
              name: __gh_s("spender"),
              ty: { v: __gh_contract_spec.ContractTypeKind.Address },
            },
            {
              name: __gh_s("difference"),
              ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Void },
          effect: __gh_client_contract.ContractMethodEffect.EffectStateChanging,
        },
        {
          name: __gh_s("allowance"),
          args: [
            {
              name: __gh_s("owner"),
              ty: { v: __gh_contract_spec.ContractTypeKind.Address },
            },
            {
              name: __gh_s("spender"),
              ty: { v: __gh_contract_spec.ContractTypeKind.Address },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.I128 },
          effect: __gh_client_contract.ContractMethodEffect.EffectReadOnly,
        },
        {
          name: __gh_s("delete_allowance"),
          args: [
            {
              name: __gh_s("spender"),
              ty: { v: __gh_contract_spec.ContractTypeKind.Address },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Void },
          effect: __gh_client_contract.ContractMethodEffect.EffectStateChanging,
        },
        {
          name: __gh_s("delete_balance"),
          args: [],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Void },
          effect: __gh_client_contract.ContractMethodEffect.EffectStateChanging,
        },
        {
          name: __gh_s("get_balance"),
          args: [],
          return_type: { v: __gh_contract_spec.ContractTypeKind.I128 },
          effect: __gh_client_contract.ContractMethodEffect.EffectReadOnly,
        },
        {
          name: __gh_s("get_balance_of"),
          args: [
            {
              name: __gh_s("addr"),
              ty: { v: __gh_contract_spec.ContractTypeKind.Address },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.I128 },
          effect: __gh_client_contract.ContractMethodEffect.EffectReadOnly,
        },
        {
          name: __gh_s("total_supply"),
          args: [],
          return_type: { v: __gh_contract_spec.ContractTypeKind.I128 },
          effect: __gh_client_contract.ContractMethodEffect.EffectReadOnly,
        },
        {
          name: __gh_s("transfer"),
          args: [
            {
              name: __gh_s("receiver"),
              ty: { v: __gh_contract_spec.ContractTypeKind.Address },
            },
            {
              name: __gh_s("amount"),
              ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Void },
          effect: __gh_client_contract.ContractMethodEffect.EffectStateChanging,
        },
        {
          name: __gh_s("transfer_from"),
          args: [
            {
              name: __gh_s("owner"),
              ty: { v: __gh_contract_spec.ContractTypeKind.Address },
            },
            {
              name: __gh_s("receiver"),
              ty: { v: __gh_contract_spec.ContractTypeKind.Address },
            },
            {
              name: __gh_s("amount"),
              ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Void },
          effect: __gh_client_contract.ContractMethodEffect.EffectStateChanging,
        },
      ],
    },
    {
      name: __gh_s("TokenBurn"),
      vers: __gh_s("0.1.84"),
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("thruput-token-if"),
                major: __gh_s("0.1"),
                module_path: __gh_s("thruput_token_if::error"),
                declared: __gh_s("TokenError"),
              },
              args: [],
            },
          },
        },
        {
          selector: 0xcd06bed6198be20bn,
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("thruput-token-controls-if"),
                major: __gh_s("0.1"),
                module_path: __gh_s("thruput_token_controls_if::error"),
                declared: __gh_s("TokenControlsError"),
              },
              args: [],
            },
          },
        },
      ],
      methods: [
        {
          name: __gh_s("burn"),
          args: [
            {
              name: __gh_s("amount"),
              ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Void },
          effect: null,
        },
        {
          name: __gh_s("burn_from"),
          args: [
            {
              name: __gh_s("owner"),
              ty: { v: __gh_contract_spec.ContractTypeKind.Address },
            },
            {
              name: __gh_s("amount"),
              ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Void },
          effect: null,
        },
      ],
    },
    {
      name: __gh_s("TokenClawback"),
      vers: __gh_s("0.1.84"),
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("thruput-token-if"),
                major: __gh_s("0.1"),
                module_path: __gh_s("thruput_token_if::error"),
                declared: __gh_s("TokenError"),
              },
              args: [],
            },
          },
        },
        {
          selector: 0xcd06bed6198be20bn,
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("thruput-token-controls-if"),
                major: __gh_s("0.1"),
                module_path: __gh_s("thruput_token_controls_if::error"),
                declared: __gh_s("TokenControlsError"),
              },
              args: [],
            },
          },
        },
      ],
      methods: [
        {
          name: __gh_s("clawback"),
          args: [
            {
              name: __gh_s("from"),
              ty: { v: __gh_contract_spec.ContractTypeKind.Address },
            },
            {
              name: __gh_s("amount"),
              ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Void },
          effect: null,
        },
      ],
    },
    {
      name: __gh_s("TokenMetadata"),
      vers: __gh_s("0.1.84"),
      throws: [],
      methods: [
        {
          name: __gh_s("decimals"),
          args: [],
          return_type: { v: __gh_contract_spec.ContractTypeKind.U32 },
          effect: null,
        },
        {
          name: __gh_s("name"),
          args: [],
          return_type: { v: __gh_contract_spec.ContractTypeKind.String },
          effect: null,
        },
        {
          name: __gh_s("symbol"),
          args: [],
          return_type: { v: __gh_contract_spec.ContractTypeKind.String },
          effect: null,
        },
      ],
    },
    {
      name: __gh_s("TokenMint"),
      vers: __gh_s("0.1.84"),
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("thruput-token-if"),
                major: __gh_s("0.1"),
                module_path: __gh_s("thruput_token_if::error"),
                declared: __gh_s("TokenError"),
              },
              args: [],
            },
          },
        },
      ],
      methods: [
        {
          name: __gh_s("mint"),
          args: [
            {
              name: __gh_s("receiver"),
              ty: { v: __gh_contract_spec.ContractTypeKind.Address },
            },
            {
              name: __gh_s("amount"),
              ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Void },
          effect: __gh_client_contract.ContractMethodEffect.EffectStateChanging,
        },
      ],
    },
    {
      name: __gh_s("TokenPermit"),
      vers: __gh_s("0.1.84"),
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("thruput-token-if"),
                major: __gh_s("0.1"),
                module_path: __gh_s("thruput_token_if::error"),
                declared: __gh_s("TokenError"),
              },
              args: [],
            },
          },
        },
        {
          selector: 0x4adae772c406a03fn,
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("thruput-token-permit-if"),
                major: __gh_s("0.1"),
                module_path: __gh_s("thruput_token_permit_if::error"),
                declared: __gh_s("TokenPermitError"),
              },
              args: [],
            },
          },
        },
      ],
      methods: [
        {
          name: __gh_s("delete_allowance_signed"),
          args: [
            {
              name: __gh_s("grant"),
              ty: {
                v: __gh_contract_spec.ContractTypeKind.SignedToken,
                signed_token_payload: {
                  v: __gh_contract_spec.ContractTypeKind.Named,
                  named: {
                    name: {
                      crate_name: __gh_s("thruput-token-permit-if"),
                      major: __gh_s("0.1"),
                      module_path: __gh_s("thruput_token_permit_if"),
                      declared: __gh_s("DeleteAllowanceGrant"),
                    },
                    args: [],
                  },
                },
              },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Void },
          effect: null,
        },
        {
          name: __gh_s("increase_allowance_signed"),
          args: [
            {
              name: __gh_s("grant"),
              ty: {
                v: __gh_contract_spec.ContractTypeKind.SignedToken,
                signed_token_payload: {
                  v: __gh_contract_spec.ContractTypeKind.Named,
                  named: {
                    name: {
                      crate_name: __gh_s("thruput-token-permit-if"),
                      major: __gh_s("0.1"),
                      module_path: __gh_s("thruput_token_permit_if"),
                      declared: __gh_s("PermitGrant"),
                    },
                    args: [],
                  },
                },
              },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Void },
          effect: null,
        },
        {
          name: __gh_s("transfer_from_signed"),
          args: [
            {
              name: __gh_s("grant"),
              ty: {
                v: __gh_contract_spec.ContractTypeKind.SignedToken,
                signed_token_payload: {
                  v: __gh_contract_spec.ContractTypeKind.Named,
                  named: {
                    name: {
                      crate_name: __gh_s("thruput-token-permit-if"),
                      major: __gh_s("0.1"),
                      module_path: __gh_s("thruput_token_permit_if"),
                      declared: __gh_s("PermitGrant"),
                    },
                    args: [],
                  },
                },
              },
            },
            {
              name: __gh_s("receiver"),
              ty: { v: __gh_contract_spec.ContractTypeKind.Address },
            },
            {
              name: __gh_s("amount"),
              ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Void },
          effect: null,
        },
      ],
    },
  ],
  type_defs: [
    {
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefEnum,
      enum_def: {
        name: {
          crate_name: __gh_s("thruput-token-controls-if"),
          major: __gh_s("0.1"),
          module_path: __gh_s("thruput_token_controls_if::error"),
          declared: __gh_s("TokenControlsError"),
        },
        variants: [
          { name: __gh_s("NotInitialized"), value: 1n },
          { name: __gh_s("Unauthorized"), value: 2n },
          { name: __gh_s("HolderNotAuthorized"), value: 3n },
          { name: __gh_s("OperationDisabled"), value: 4n },
          { name: __gh_s("InvalidPolicy"), value: 5n },
        ],
      },
    },
    {
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefEnum,
      enum_def: {
        name: {
          crate_name: __gh_s("thruput-token-if"),
          major: __gh_s("0.1"),
          module_path: __gh_s("thruput_token_if::error"),
          declared: __gh_s("TokenError"),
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
    {
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefStruct,
      struct_def: {
        name: {
          crate_name: __gh_s("thruput-token-permit-if"),
          major: __gh_s("0.1"),
          module_path: __gh_s("thruput_token_permit_if"),
          declared: __gh_s("DeleteAllowanceGrant"),
        },
        type_params: [],
        fields: [
          {
            name: __gh_s("spender"),
            ty: { v: __gh_contract_spec.ContractTypeKind.Address },
          },
        ],
      },
    },
    {
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefStruct,
      struct_def: {
        name: {
          crate_name: __gh_s("thruput-token-permit-if"),
          major: __gh_s("0.1"),
          module_path: __gh_s("thruput_token_permit_if"),
          declared: __gh_s("PermitGrant"),
        },
        type_params: [],
        fields: [
          {
            name: __gh_s("spender"),
            ty: { v: __gh_contract_spec.ContractTypeKind.Address },
          },
          {
            name: __gh_s("amount"),
            ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
          },
        ],
      },
    },
    {
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefEnum,
      enum_def: {
        name: {
          crate_name: __gh_s("thruput-token-permit-if"),
          major: __gh_s("0.1"),
          module_path: __gh_s("thruput_token_permit_if::error"),
          declared: __gh_s("TokenPermitError"),
        },
        variants: [
          { name: __gh_s("NotSpender"), value: 1n },
          { name: __gh_s("ExceedsGrant"), value: 2n },
        ],
      },
    },
  ],
  events: [
    {
      name: {
        crate_name: __gh_s("thruput-token-controls-if"),
        major: __gh_s("0.1"),
        module_path: __gh_s("thruput_token_controls_if::events"),
        declared: __gh_s("ClawbackEvent"),
      },
      signature: __gh_protocol.topic(
        __gh_protocol_utils.fromHex(
          "dfcf2e9a9c1305ee7c2d35d73f9a9d3c2f59c38a6460df5b57a662de1de72f7a",
        ),
      ),
      topics: [
        {
          name: __gh_s("from"),
          ty: { v: __gh_contract_spec.ContractTypeKind.Address },
        },
      ],
      fields: [
        {
          name: __gh_s("amount"),
          ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
        },
      ],
    },
    {
      name: {
        crate_name: __gh_s("thruput-token-if"),
        major: __gh_s("0.1"),
        module_path: __gh_s("thruput_token_if::events"),
        declared: __gh_s("AllowanceChangeEvent"),
      },
      signature: __gh_protocol.topic(
        __gh_protocol_utils.fromHex(
          "5d80d347d1afc1f9992a8f9f06db6d91398b58de1a7997341f381e9a138963ee",
        ),
      ),
      topics: [
        {
          name: __gh_s("owner"),
          ty: { v: __gh_contract_spec.ContractTypeKind.Address },
        },
        {
          name: __gh_s("spender"),
          ty: { v: __gh_contract_spec.ContractTypeKind.Address },
        },
      ],
      fields: [
        {
          name: __gh_s("difference"),
          ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
        },
      ],
    },
    {
      name: {
        crate_name: __gh_s("thruput-token-if"),
        major: __gh_s("0.1"),
        module_path: __gh_s("thruput_token_if::events"),
        declared: __gh_s("AllowanceDeleteEvent"),
      },
      signature: __gh_protocol.topic(
        __gh_protocol_utils.fromHex(
          "ce118d1a30f3a189d2a0e316ca49d855cc9b1dc0484465b2720b60e3cc007fac",
        ),
      ),
      topics: [
        {
          name: __gh_s("owner"),
          ty: { v: __gh_contract_spec.ContractTypeKind.Address },
        },
        {
          name: __gh_s("spender"),
          ty: { v: __gh_contract_spec.ContractTypeKind.Address },
        },
      ],
      fields: [
        {
          name: __gh_s("removed"),
          ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
        },
      ],
    },
    {
      name: {
        crate_name: __gh_s("thruput-token-if"),
        major: __gh_s("0.1"),
        module_path: __gh_s("thruput_token_if::events"),
        declared: __gh_s("BurnEvent"),
      },
      signature: __gh_protocol.topic(
        __gh_protocol_utils.fromHex(
          "b11f93c48a2536d0e7bfddac09df3b684e2450168b35fe5aa8e04d94c4db789d",
        ),
      ),
      topics: [
        {
          name: __gh_s("from"),
          ty: { v: __gh_contract_spec.ContractTypeKind.Address },
        },
      ],
      fields: [
        {
          name: __gh_s("amount"),
          ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
        },
      ],
    },
    {
      name: {
        crate_name: __gh_s("thruput-token-if"),
        major: __gh_s("0.1"),
        module_path: __gh_s("thruput_token_if::events"),
        declared: __gh_s("MintEvent"),
      },
      signature: __gh_protocol.topic(
        __gh_protocol_utils.fromHex(
          "91a7e6523035d36461152a35f3cb28799199d2832101e7769e521c3895fb1fed",
        ),
      ),
      topics: [
        {
          name: __gh_s("to"),
          ty: { v: __gh_contract_spec.ContractTypeKind.Address },
        },
      ],
      fields: [
        {
          name: __gh_s("amount"),
          ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
        },
      ],
    },
    {
      name: {
        crate_name: __gh_s("thruput-token-if"),
        major: __gh_s("0.1"),
        module_path: __gh_s("thruput_token_if::events"),
        declared: __gh_s("TransferEvent"),
      },
      signature: __gh_protocol.topic(
        __gh_protocol_utils.fromHex(
          "a573b6e2ba82b03cbaa55f90736c34750bb227fd48e0380418fae66bb8830945",
        ),
      ),
      topics: [
        {
          name: __gh_s("from"),
          ty: { v: __gh_contract_spec.ContractTypeKind.Address },
        },
        {
          name: __gh_s("to"),
          ty: { v: __gh_contract_spec.ContractTypeKind.Address },
        },
      ],
      fields: [
        {
          name: __gh_s("amount"),
          ty: { v: __gh_contract_spec.ContractTypeKind.I128 },
        },
      ],
    },
  ],
};

const __gh_codecs = __gh_client_contract.createContractCodecContext(
  spec.type_defs,
);

export const ExampleInit = {
  v0_1: {
    initialize: __gh_client_contract.defineContractMethod<
      ExampleInit.v0_1.InitializeArgs,
      ExampleInit.v0_1.InitializeResult,
      ExampleInit.v0_1.DeclaredException
    >({
      interfaceName: "ExampleInit",
      interfaceVersion: "0.1.0",
      abiName: "initialize",
      publicName: "initialize",
      entrypoint: __gh_entrypoints.ExampleInit.v0_1.initialize,
      effect: spec.interfaces[0]!.methods[0]!.effect,
      args: [
        {
          abiName: "administrator",
          publicName: "administrator",
          type: spec.interfaces[0]!.methods[0]!.args[0]!.ty,
        },
      ],
      returnType: spec.interfaces[0]!.methods[0]!.return_type,
      throws: [],
      codecs: __gh_codecs,
    }),
  },
} as const;

export const InterfaceDiscovery = {
  v0_1: {
    supportsInterface: __gh_client_contract.defineContractMethod<
      InterfaceDiscovery.v0_1.SupportsInterfaceArgs,
      InterfaceDiscovery.v0_1.SupportsInterfaceResult,
      InterfaceDiscovery.v0_1.DeclaredException
    >({
      interfaceName: "InterfaceDiscovery",
      interfaceVersion: "0.1.84",
      abiName: "supports_interface",
      publicName: "supportsInterface",
      entrypoint: __gh_entrypoints.InterfaceDiscovery.v0_1.supportsInterface,
      effect: spec.interfaces[1]!.methods[0]!.effect,
      args: [
        {
          abiName: "interface_id",
          publicName: "interfaceId",
          type: spec.interfaces[1]!.methods[0]!.args[0]!.ty,
        },
      ],
      returnType: spec.interfaces[1]!.methods[0]!.return_type,
      throws: [],
      codecs: __gh_codecs,
    }),
    supportsInterfaces: __gh_client_contract.defineContractMethod<
      InterfaceDiscovery.v0_1.SupportsInterfacesArgs,
      InterfaceDiscovery.v0_1.SupportsInterfacesResult,
      InterfaceDiscovery.v0_1.DeclaredException
    >({
      interfaceName: "InterfaceDiscovery",
      interfaceVersion: "0.1.84",
      abiName: "supports_interfaces",
      publicName: "supportsInterfaces",
      entrypoint: __gh_entrypoints.InterfaceDiscovery.v0_1.supportsInterfaces,
      effect: spec.interfaces[1]!.methods[1]!.effect,
      args: [
        {
          abiName: "interface_ids",
          publicName: "interfaceIds",
          type: spec.interfaces[1]!.methods[1]!.args[0]!.ty,
        },
      ],
      returnType: spec.interfaces[1]!.methods[1]!.return_type,
      throws: [],
      codecs: __gh_codecs,
    }),
  },
} as const;

export const MetadataInit = {
  v0_1: {
    initialize: __gh_client_contract.defineContractMethod<
      MetadataInit.v0_1.InitializeArgs,
      MetadataInit.v0_1.InitializeResult,
      MetadataInit.v0_1.DeclaredException
    >({
      interfaceName: "MetadataInit",
      interfaceVersion: "0.1.0",
      abiName: "initialize",
      publicName: "initialize",
      entrypoint: __gh_entrypoints.MetadataInit.v0_1.initialize,
      effect: spec.interfaces[2]!.methods[0]!.effect,
      args: [
        {
          abiName: "administrator",
          publicName: "administrator",
          type: spec.interfaces[2]!.methods[0]!.args[0]!.ty,
        },
        {
          abiName: "name",
          publicName: "name",
          type: spec.interfaces[2]!.methods[0]!.args[1]!.ty,
        },
        {
          abiName: "symbol",
          publicName: "symbol",
          type: spec.interfaces[2]!.methods[0]!.args[2]!.ty,
        },
        {
          abiName: "decimals",
          publicName: "decimals",
          type: spec.interfaces[2]!.methods[0]!.args[3]!.ty,
        },
      ],
      returnType: spec.interfaces[2]!.methods[0]!.return_type,
      throws: [],
      codecs: __gh_codecs,
    }),
  },
} as const;

export const Token = {
  v0_1: {
    /** Declared effect: stateChanging. Author declaration; not compiler/runtime enforced. */
    adjustAllowance: __gh_client_contract.defineContractMethod<
      Token.v0_1.AdjustAllowanceArgs,
      Token.v0_1.AdjustAllowanceResult,
      Token.v0_1.DeclaredException
    >({
      interfaceName: "Token",
      interfaceVersion: "0.1.84",
      abiName: "adjust_allowance",
      publicName: "adjustAllowance",
      entrypoint: __gh_entrypoints.Token.v0_1.adjustAllowance,
      effect: spec.interfaces[3]!.methods[0]!.effect,
      args: [
        {
          abiName: "spender",
          publicName: "spender",
          type: spec.interfaces[3]!.methods[0]!.args[0]!.ty,
        },
        {
          abiName: "difference",
          publicName: "difference",
          type: spec.interfaces[3]!.methods[0]!.args[1]!.ty,
        },
      ],
      returnType: spec.interfaces[3]!.methods[0]!.return_type,
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          name: "TokenError",
          type: spec.interfaces[3]!.throws[0]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    /** Declared effect: readOnly. Author declaration; not compiler/runtime enforced. */
    allowance: __gh_client_contract.defineContractMethod<
      Token.v0_1.AllowanceArgs,
      Token.v0_1.AllowanceResult,
      Token.v0_1.DeclaredException
    >({
      interfaceName: "Token",
      interfaceVersion: "0.1.84",
      abiName: "allowance",
      publicName: "allowance",
      entrypoint: __gh_entrypoints.Token.v0_1.allowance,
      effect: spec.interfaces[3]!.methods[1]!.effect,
      args: [
        {
          abiName: "owner",
          publicName: "owner",
          type: spec.interfaces[3]!.methods[1]!.args[0]!.ty,
        },
        {
          abiName: "spender",
          publicName: "spender",
          type: spec.interfaces[3]!.methods[1]!.args[1]!.ty,
        },
      ],
      returnType: spec.interfaces[3]!.methods[1]!.return_type,
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          name: "TokenError",
          type: spec.interfaces[3]!.throws[0]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    /** Declared effect: stateChanging. Author declaration; not compiler/runtime enforced. */
    deleteAllowance: __gh_client_contract.defineContractMethod<
      Token.v0_1.DeleteAllowanceArgs,
      Token.v0_1.DeleteAllowanceResult,
      Token.v0_1.DeclaredException
    >({
      interfaceName: "Token",
      interfaceVersion: "0.1.84",
      abiName: "delete_allowance",
      publicName: "deleteAllowance",
      entrypoint: __gh_entrypoints.Token.v0_1.deleteAllowance,
      effect: spec.interfaces[3]!.methods[2]!.effect,
      args: [
        {
          abiName: "spender",
          publicName: "spender",
          type: spec.interfaces[3]!.methods[2]!.args[0]!.ty,
        },
      ],
      returnType: spec.interfaces[3]!.methods[2]!.return_type,
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          name: "TokenError",
          type: spec.interfaces[3]!.throws[0]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    /** Declared effect: stateChanging. Author declaration; not compiler/runtime enforced. */
    deleteBalance: __gh_client_contract.defineContractMethod<
      Token.v0_1.DeleteBalanceArgs,
      Token.v0_1.DeleteBalanceResult,
      Token.v0_1.DeclaredException
    >({
      interfaceName: "Token",
      interfaceVersion: "0.1.84",
      abiName: "delete_balance",
      publicName: "deleteBalance",
      entrypoint: __gh_entrypoints.Token.v0_1.deleteBalance,
      effect: spec.interfaces[3]!.methods[3]!.effect,
      args: [],
      returnType: spec.interfaces[3]!.methods[3]!.return_type,
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          name: "TokenError",
          type: spec.interfaces[3]!.throws[0]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    /** Declared effect: readOnly. Author declaration; not compiler/runtime enforced. */
    getBalance: __gh_client_contract.defineContractMethod<
      Token.v0_1.GetBalanceArgs,
      Token.v0_1.GetBalanceResult,
      Token.v0_1.DeclaredException
    >({
      interfaceName: "Token",
      interfaceVersion: "0.1.84",
      abiName: "get_balance",
      publicName: "getBalance",
      entrypoint: __gh_entrypoints.Token.v0_1.getBalance,
      effect: spec.interfaces[3]!.methods[4]!.effect,
      args: [],
      returnType: spec.interfaces[3]!.methods[4]!.return_type,
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          name: "TokenError",
          type: spec.interfaces[3]!.throws[0]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    /** Declared effect: readOnly. Author declaration; not compiler/runtime enforced. */
    getBalanceOf: __gh_client_contract.defineContractMethod<
      Token.v0_1.GetBalanceOfArgs,
      Token.v0_1.GetBalanceOfResult,
      Token.v0_1.DeclaredException
    >({
      interfaceName: "Token",
      interfaceVersion: "0.1.84",
      abiName: "get_balance_of",
      publicName: "getBalanceOf",
      entrypoint: __gh_entrypoints.Token.v0_1.getBalanceOf,
      effect: spec.interfaces[3]!.methods[5]!.effect,
      args: [
        {
          abiName: "addr",
          publicName: "addr",
          type: spec.interfaces[3]!.methods[5]!.args[0]!.ty,
        },
      ],
      returnType: spec.interfaces[3]!.methods[5]!.return_type,
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          name: "TokenError",
          type: spec.interfaces[3]!.throws[0]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    /** Declared effect: readOnly. Author declaration; not compiler/runtime enforced. */
    totalSupply: __gh_client_contract.defineContractMethod<
      Token.v0_1.TotalSupplyArgs,
      Token.v0_1.TotalSupplyResult,
      Token.v0_1.DeclaredException
    >({
      interfaceName: "Token",
      interfaceVersion: "0.1.84",
      abiName: "total_supply",
      publicName: "totalSupply",
      entrypoint: __gh_entrypoints.Token.v0_1.totalSupply,
      effect: spec.interfaces[3]!.methods[6]!.effect,
      args: [],
      returnType: spec.interfaces[3]!.methods[6]!.return_type,
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          name: "TokenError",
          type: spec.interfaces[3]!.throws[0]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    /** Declared effect: stateChanging. Author declaration; not compiler/runtime enforced. */
    transfer: __gh_client_contract.defineContractMethod<
      Token.v0_1.TransferArgs,
      Token.v0_1.TransferResult,
      Token.v0_1.DeclaredException
    >({
      interfaceName: "Token",
      interfaceVersion: "0.1.84",
      abiName: "transfer",
      publicName: "transfer",
      entrypoint: __gh_entrypoints.Token.v0_1.transfer,
      effect: spec.interfaces[3]!.methods[7]!.effect,
      args: [
        {
          abiName: "receiver",
          publicName: "receiver",
          type: spec.interfaces[3]!.methods[7]!.args[0]!.ty,
        },
        {
          abiName: "amount",
          publicName: "amount",
          type: spec.interfaces[3]!.methods[7]!.args[1]!.ty,
        },
      ],
      returnType: spec.interfaces[3]!.methods[7]!.return_type,
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          name: "TokenError",
          type: spec.interfaces[3]!.throws[0]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    /** Declared effect: stateChanging. Author declaration; not compiler/runtime enforced. */
    transferFrom: __gh_client_contract.defineContractMethod<
      Token.v0_1.TransferFromArgs,
      Token.v0_1.TransferFromResult,
      Token.v0_1.DeclaredException
    >({
      interfaceName: "Token",
      interfaceVersion: "0.1.84",
      abiName: "transfer_from",
      publicName: "transferFrom",
      entrypoint: __gh_entrypoints.Token.v0_1.transferFrom,
      effect: spec.interfaces[3]!.methods[8]!.effect,
      args: [
        {
          abiName: "owner",
          publicName: "owner",
          type: spec.interfaces[3]!.methods[8]!.args[0]!.ty,
        },
        {
          abiName: "receiver",
          publicName: "receiver",
          type: spec.interfaces[3]!.methods[8]!.args[1]!.ty,
        },
        {
          abiName: "amount",
          publicName: "amount",
          type: spec.interfaces[3]!.methods[8]!.args[2]!.ty,
        },
      ],
      returnType: spec.interfaces[3]!.methods[8]!.return_type,
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          name: "TokenError",
          type: spec.interfaces[3]!.throws[0]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
  },
} as const;

export const TokenBurn = {
  v0_1: {
    burn: __gh_client_contract.defineContractMethod<
      TokenBurn.v0_1.BurnArgs,
      TokenBurn.v0_1.BurnResult,
      TokenBurn.v0_1.DeclaredException
    >({
      interfaceName: "TokenBurn",
      interfaceVersion: "0.1.84",
      abiName: "burn",
      publicName: "burn",
      entrypoint: __gh_entrypoints.TokenBurn.v0_1.burn,
      effect: spec.interfaces[4]!.methods[0]!.effect,
      args: [
        {
          abiName: "amount",
          publicName: "amount",
          type: spec.interfaces[4]!.methods[0]!.args[0]!.ty,
        },
      ],
      returnType: spec.interfaces[4]!.methods[0]!.return_type,
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          name: "TokenError",
          type: spec.interfaces[4]!.throws[0]!.ty,
        },
        {
          selector: 0xcd06bed6198be20bn,
          name: "TokenControlsError",
          type: spec.interfaces[4]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    burnFrom: __gh_client_contract.defineContractMethod<
      TokenBurn.v0_1.BurnFromArgs,
      TokenBurn.v0_1.BurnFromResult,
      TokenBurn.v0_1.DeclaredException
    >({
      interfaceName: "TokenBurn",
      interfaceVersion: "0.1.84",
      abiName: "burn_from",
      publicName: "burnFrom",
      entrypoint: __gh_entrypoints.TokenBurn.v0_1.burnFrom,
      effect: spec.interfaces[4]!.methods[1]!.effect,
      args: [
        {
          abiName: "owner",
          publicName: "owner",
          type: spec.interfaces[4]!.methods[1]!.args[0]!.ty,
        },
        {
          abiName: "amount",
          publicName: "amount",
          type: spec.interfaces[4]!.methods[1]!.args[1]!.ty,
        },
      ],
      returnType: spec.interfaces[4]!.methods[1]!.return_type,
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          name: "TokenError",
          type: spec.interfaces[4]!.throws[0]!.ty,
        },
        {
          selector: 0xcd06bed6198be20bn,
          name: "TokenControlsError",
          type: spec.interfaces[4]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
  },
} as const;

export const TokenClawback = {
  v0_1: {
    clawback: __gh_client_contract.defineContractMethod<
      TokenClawback.v0_1.ClawbackArgs,
      TokenClawback.v0_1.ClawbackResult,
      TokenClawback.v0_1.DeclaredException
    >({
      interfaceName: "TokenClawback",
      interfaceVersion: "0.1.84",
      abiName: "clawback",
      publicName: "clawback",
      entrypoint: __gh_entrypoints.TokenClawback.v0_1.clawback,
      effect: spec.interfaces[5]!.methods[0]!.effect,
      args: [
        {
          abiName: "from",
          publicName: "from",
          type: spec.interfaces[5]!.methods[0]!.args[0]!.ty,
        },
        {
          abiName: "amount",
          publicName: "amount",
          type: spec.interfaces[5]!.methods[0]!.args[1]!.ty,
        },
      ],
      returnType: spec.interfaces[5]!.methods[0]!.return_type,
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          name: "TokenError",
          type: spec.interfaces[5]!.throws[0]!.ty,
        },
        {
          selector: 0xcd06bed6198be20bn,
          name: "TokenControlsError",
          type: spec.interfaces[5]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
  },
} as const;

export const TokenMetadata = {
  v0_1: {
    decimals: __gh_client_contract.defineContractMethod<
      TokenMetadata.v0_1.DecimalsArgs,
      TokenMetadata.v0_1.DecimalsResult,
      TokenMetadata.v0_1.DeclaredException
    >({
      interfaceName: "TokenMetadata",
      interfaceVersion: "0.1.84",
      abiName: "decimals",
      publicName: "decimals",
      entrypoint: __gh_entrypoints.TokenMetadata.v0_1.decimals,
      effect: spec.interfaces[6]!.methods[0]!.effect,
      args: [],
      returnType: spec.interfaces[6]!.methods[0]!.return_type,
      throws: [],
      codecs: __gh_codecs,
    }),
    name: __gh_client_contract.defineContractMethod<
      TokenMetadata.v0_1.NameArgs,
      TokenMetadata.v0_1.NameResult,
      TokenMetadata.v0_1.DeclaredException
    >({
      interfaceName: "TokenMetadata",
      interfaceVersion: "0.1.84",
      abiName: "name",
      publicName: "name",
      entrypoint: __gh_entrypoints.TokenMetadata.v0_1.name,
      effect: spec.interfaces[6]!.methods[1]!.effect,
      args: [],
      returnType: spec.interfaces[6]!.methods[1]!.return_type,
      throws: [],
      codecs: __gh_codecs,
    }),
    symbol: __gh_client_contract.defineContractMethod<
      TokenMetadata.v0_1.SymbolArgs,
      TokenMetadata.v0_1.SymbolResult,
      TokenMetadata.v0_1.DeclaredException
    >({
      interfaceName: "TokenMetadata",
      interfaceVersion: "0.1.84",
      abiName: "symbol",
      publicName: "symbol",
      entrypoint: __gh_entrypoints.TokenMetadata.v0_1.symbol,
      effect: spec.interfaces[6]!.methods[2]!.effect,
      args: [],
      returnType: spec.interfaces[6]!.methods[2]!.return_type,
      throws: [],
      codecs: __gh_codecs,
    }),
  },
} as const;

export const TokenMint = {
  v0_1: {
    /** Declared effect: stateChanging. Author declaration; not compiler/runtime enforced. */
    mint: __gh_client_contract.defineContractMethod<
      TokenMint.v0_1.MintArgs,
      TokenMint.v0_1.MintResult,
      TokenMint.v0_1.DeclaredException
    >({
      interfaceName: "TokenMint",
      interfaceVersion: "0.1.84",
      abiName: "mint",
      publicName: "mint",
      entrypoint: __gh_entrypoints.TokenMint.v0_1.mint,
      effect: spec.interfaces[7]!.methods[0]!.effect,
      args: [
        {
          abiName: "receiver",
          publicName: "receiver",
          type: spec.interfaces[7]!.methods[0]!.args[0]!.ty,
        },
        {
          abiName: "amount",
          publicName: "amount",
          type: spec.interfaces[7]!.methods[0]!.args[1]!.ty,
        },
      ],
      returnType: spec.interfaces[7]!.methods[0]!.return_type,
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          name: "TokenError",
          type: spec.interfaces[7]!.throws[0]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
  },
} as const;

export const TokenPermit = {
  v0_1: {
    deleteAllowanceSigned: __gh_client_contract.defineContractMethod<
      TokenPermit.v0_1.DeleteAllowanceSignedArgs,
      TokenPermit.v0_1.DeleteAllowanceSignedResult,
      TokenPermit.v0_1.DeclaredException
    >({
      interfaceName: "TokenPermit",
      interfaceVersion: "0.1.84",
      abiName: "delete_allowance_signed",
      publicName: "deleteAllowanceSigned",
      entrypoint: __gh_entrypoints.TokenPermit.v0_1.deleteAllowanceSigned,
      effect: spec.interfaces[8]!.methods[0]!.effect,
      args: [
        {
          abiName: "grant",
          publicName: "grant",
          type: spec.interfaces[8]!.methods[0]!.args[0]!.ty,
        },
      ],
      returnType: spec.interfaces[8]!.methods[0]!.return_type,
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          name: "TokenError",
          type: spec.interfaces[8]!.throws[0]!.ty,
        },
        {
          selector: 0x4adae772c406a03fn,
          name: "TokenPermitError",
          type: spec.interfaces[8]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    increaseAllowanceSigned: __gh_client_contract.defineContractMethod<
      TokenPermit.v0_1.IncreaseAllowanceSignedArgs,
      TokenPermit.v0_1.IncreaseAllowanceSignedResult,
      TokenPermit.v0_1.DeclaredException
    >({
      interfaceName: "TokenPermit",
      interfaceVersion: "0.1.84",
      abiName: "increase_allowance_signed",
      publicName: "increaseAllowanceSigned",
      entrypoint: __gh_entrypoints.TokenPermit.v0_1.increaseAllowanceSigned,
      effect: spec.interfaces[8]!.methods[1]!.effect,
      args: [
        {
          abiName: "grant",
          publicName: "grant",
          type: spec.interfaces[8]!.methods[1]!.args[0]!.ty,
        },
      ],
      returnType: spec.interfaces[8]!.methods[1]!.return_type,
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          name: "TokenError",
          type: spec.interfaces[8]!.throws[0]!.ty,
        },
        {
          selector: 0x4adae772c406a03fn,
          name: "TokenPermitError",
          type: spec.interfaces[8]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    transferFromSigned: __gh_client_contract.defineContractMethod<
      TokenPermit.v0_1.TransferFromSignedArgs,
      TokenPermit.v0_1.TransferFromSignedResult,
      TokenPermit.v0_1.DeclaredException
    >({
      interfaceName: "TokenPermit",
      interfaceVersion: "0.1.84",
      abiName: "transfer_from_signed",
      publicName: "transferFromSigned",
      entrypoint: __gh_entrypoints.TokenPermit.v0_1.transferFromSigned,
      effect: spec.interfaces[8]!.methods[2]!.effect,
      args: [
        {
          abiName: "grant",
          publicName: "grant",
          type: spec.interfaces[8]!.methods[2]!.args[0]!.ty,
        },
        {
          abiName: "receiver",
          publicName: "receiver",
          type: spec.interfaces[8]!.methods[2]!.args[1]!.ty,
        },
        {
          abiName: "amount",
          publicName: "amount",
          type: spec.interfaces[8]!.methods[2]!.args[2]!.ty,
        },
      ],
      returnType: spec.interfaces[8]!.methods[2]!.return_type,
      throws: [
        {
          selector: 0x1919b9fd41187557n,
          name: "TokenError",
          type: spec.interfaces[8]!.throws[0]!.ty,
        },
        {
          selector: 0x4adae772c406a03fn,
          name: "TokenPermitError",
          type: spec.interfaces[8]!.throws[1]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
  },
} as const;

export const thruput_token_controls_if = {
  v0_1: {
    error: {
      TokenControlsError: {
        NotInitialized: 1n,
        Unauthorized: 2n,
        HolderNotAuthorized: 3n,
        OperationDisabled: 4n,
        InvalidPolicy: 5n,
      },
    },
    events: {
      ClawbackEvent: __gh_client_contract.defineContractEvent<
        "ClawbackEvent",
        thruput_token_controls_if.v0_1.events.ClawbackEvent["topics"],
        thruput_token_controls_if.v0_1.events.ClawbackEvent["fields"],
        thruput_token_controls_if.v0_1.events.ClawbackEventFilter
      >({
        name: "ClawbackEvent",
        signature: spec.events[0]!.signature,
        topics: [
          {
            name: "from",
            type: spec.events[0]!.topics[0]!.ty,
            representation: "address",
          },
        ],
        fields: [{ name: "amount", type: spec.events[0]!.fields[0]!.ty }],
        codecs: __gh_codecs,
      }),
    },
  },
} as const;

export const thruput_token_if = {
  v0_1: {
    error: {
      TokenError: {
        AlreadyInitialized: 1n,
        MustBeContractOwner: 2n,
        TooLarge: 3n,
        BalanceNotZero: 4n,
        NegativeAmount: 5n,
        Internal: 100n,
      },
    },
    events: {
      AllowanceChangeEvent: __gh_client_contract.defineContractEvent<
        "AllowanceChangeEvent",
        thruput_token_if.v0_1.events.AllowanceChangeEvent["topics"],
        thruput_token_if.v0_1.events.AllowanceChangeEvent["fields"],
        thruput_token_if.v0_1.events.AllowanceChangeEventFilter
      >({
        name: "AllowanceChangeEvent",
        signature: spec.events[1]!.signature,
        topics: [
          {
            name: "owner",
            type: spec.events[1]!.topics[0]!.ty,
            representation: "address",
          },
          {
            name: "spender",
            type: spec.events[1]!.topics[1]!.ty,
            representation: "address",
          },
        ],
        fields: [{ name: "difference", type: spec.events[1]!.fields[0]!.ty }],
        codecs: __gh_codecs,
      }),
      AllowanceDeleteEvent: __gh_client_contract.defineContractEvent<
        "AllowanceDeleteEvent",
        thruput_token_if.v0_1.events.AllowanceDeleteEvent["topics"],
        thruput_token_if.v0_1.events.AllowanceDeleteEvent["fields"],
        thruput_token_if.v0_1.events.AllowanceDeleteEventFilter
      >({
        name: "AllowanceDeleteEvent",
        signature: spec.events[2]!.signature,
        topics: [
          {
            name: "owner",
            type: spec.events[2]!.topics[0]!.ty,
            representation: "address",
          },
          {
            name: "spender",
            type: spec.events[2]!.topics[1]!.ty,
            representation: "address",
          },
        ],
        fields: [{ name: "removed", type: spec.events[2]!.fields[0]!.ty }],
        codecs: __gh_codecs,
      }),
      BurnEvent: __gh_client_contract.defineContractEvent<
        "BurnEvent",
        thruput_token_if.v0_1.events.BurnEvent["topics"],
        thruput_token_if.v0_1.events.BurnEvent["fields"],
        thruput_token_if.v0_1.events.BurnEventFilter
      >({
        name: "BurnEvent",
        signature: spec.events[3]!.signature,
        topics: [
          {
            name: "from",
            type: spec.events[3]!.topics[0]!.ty,
            representation: "address",
          },
        ],
        fields: [{ name: "amount", type: spec.events[3]!.fields[0]!.ty }],
        codecs: __gh_codecs,
      }),
      MintEvent: __gh_client_contract.defineContractEvent<
        "MintEvent",
        thruput_token_if.v0_1.events.MintEvent["topics"],
        thruput_token_if.v0_1.events.MintEvent["fields"],
        thruput_token_if.v0_1.events.MintEventFilter
      >({
        name: "MintEvent",
        signature: spec.events[4]!.signature,
        topics: [
          {
            name: "to",
            type: spec.events[4]!.topics[0]!.ty,
            representation: "address",
          },
        ],
        fields: [{ name: "amount", type: spec.events[4]!.fields[0]!.ty }],
        codecs: __gh_codecs,
      }),
      TransferEvent: __gh_client_contract.defineContractEvent<
        "TransferEvent",
        thruput_token_if.v0_1.events.TransferEvent["topics"],
        thruput_token_if.v0_1.events.TransferEvent["fields"],
        thruput_token_if.v0_1.events.TransferEventFilter
      >({
        name: "TransferEvent",
        signature: spec.events[5]!.signature,
        topics: [
          {
            name: "from",
            type: spec.events[5]!.topics[0]!.ty,
            representation: "address",
          },
          {
            name: "to",
            type: spec.events[5]!.topics[1]!.ty,
            representation: "address",
          },
        ],
        fields: [{ name: "amount", type: spec.events[5]!.fields[0]!.ty }],
        codecs: __gh_codecs,
      }),
    },
  },
} as const;

export const thruput_token_permit_if = {
  v0_1: {
    error: {
      TokenPermitError: {
        NotSpender: 1n,
        ExceedsGrant: 2n,
      },
    },
  },
} as const;

export type ExampleInitEvent =
  | thruput_token_controls_if.v0_1.events.ClawbackEvent
  | thruput_token_if.v0_1.events.AllowanceChangeEvent
  | thruput_token_if.v0_1.events.AllowanceDeleteEvent
  | thruput_token_if.v0_1.events.BurnEvent
  | thruput_token_if.v0_1.events.MintEvent
  | thruput_token_if.v0_1.events.TransferEvent;

export function decodeEvent(__gh_event: {
  topics: globalThis.Uint8Array[];
  data: globalThis.Uint8Array;
}): ExampleInitEvent | null {
  return (
    thruput_token_controls_if.v0_1.events.ClawbackEvent.decode(__gh_event) ??
    thruput_token_if.v0_1.events.AllowanceChangeEvent.decode(__gh_event) ??
    thruput_token_if.v0_1.events.AllowanceDeleteEvent.decode(__gh_event) ??
    thruput_token_if.v0_1.events.BurnEvent.decode(__gh_event) ??
    thruput_token_if.v0_1.events.MintEvent.decode(__gh_event) ??
    thruput_token_if.v0_1.events.TransferEvent.decode(__gh_event)
  );
}

// The types the namespaces above refer to, under names no declaration can capture.
export namespace __gh_codegen {
  export type thruput_token_controls_if$v0_1$error$TokenControlsError =
    thruput_token_controls_if.v0_1.error.TokenControlsError;
  export type thruput_token_if$v0_1$error$TokenError =
    thruput_token_if.v0_1.error.TokenError;
  export type thruput_token_permit_if$v0_1$DeleteAllowanceGrant =
    thruput_token_permit_if.v0_1.DeleteAllowanceGrant;
  export type thruput_token_permit_if$v0_1$PermitGrant =
    thruput_token_permit_if.v0_1.PermitGrant;
  export type thruput_token_permit_if$v0_1$error$TokenPermitError =
    thruput_token_permit_if.v0_1.error.TokenPermitError;
}
