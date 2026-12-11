// Generated from permit_wallet.spec.xdr - PermitWallet interface v0.1.0
// Generated from permit_wallet.spec.xdr - SignedOp interface v0.2.0
// DO NOT EDIT. Re-run codegen to update.

import * as __gh_protocol from "@thruputchain/protocol";
import * as __gh_protocol_utils from "@thruputchain/protocol/utils";
import * as __gh_contract_spec from "@thruputchain/contract-spec";
import * as __gh_client_contract from "@thruputchain/client/contract";
import * as __gh_signed_op from "@thruputchain/client/signed-op";

const __gh_s = __gh_contract_spec.contractSpecString;

const __gh_entrypoints = {
  PermitWallet: {
    v0_1: {
      initialize: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("cb426eac1bd778f9"),
      ),
      owner: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("bafa64f3d813d0eb"),
      ),
      prune: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("501f951d8e947578"),
      ),
      rotateOwner: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("165c805bf4ca9375"),
      ),
    },
  },
  SignedOp: {
    v0_2: {
      executeSignedOp: __gh_protocol.contractEntrypointID(
        __gh_protocol_utils.fromHex("d60af12120609d18"),
      ),
    },
  },
} as const;

export namespace permit_wallet {
  export namespace v0_1 {
    export type WalletError = 1n | 2n;

    export type WalletRequest =
      | {
          case: "Permit";
          value: readonly [
            __gh_codegen.thruput_erc20_permit_if$v0_1$PermitRequest,
          ];
        }
      | {
          case: "DeleteAllowance";
          value: readonly [
            __gh_codegen.thruput_erc20_permit_if$v0_1$DeleteAllowanceRequest,
          ];
        };
  }
}

export namespace thruput_erc20_permit_if {
  export namespace v0_1 {
    export interface DeleteAllowanceGrant {
      spender: __gh_protocol.ContractAddress;
    }

    export interface DeleteAllowanceRequest {
      token: __gh_protocol.ContractAddress;
      spender: __gh_protocol.ContractAddress;
    }

    export interface PermitGrant {
      spender: __gh_protocol.ContractAddress;
      amount: bigint;
    }

    export interface PermitRequest {
      token: __gh_protocol.ContractAddress;
      spender: __gh_protocol.ContractAddress;
      amount: bigint;
    }
  }
}

export namespace thruput_signed_op_if {
  export namespace v0_1 {
    export interface Operation<T> {
      block_expiry_height: bigint;
      nonce: bigint;
      body: T;
    }

    export namespace error {
      export type SignedOpError = 1n | 2n | 3n | 4n | 5n;
    }
  }
}

export namespace PermitWallet {
  export namespace v0_1 {
    export interface InitializeArgs {
      administrator: __gh_protocol.ContractAddress;
      owner: __gh_client_contract.FixedBytes<32>;
    }
    export type InitializeResult = void;

    export type OwnerArgs = void;
    export type OwnerResult = __gh_client_contract.FixedBytes<32>;

    export interface PruneArgs {
      blockExpiryHeight: bigint;
      nonce: bigint;
    }
    export type PruneResult = void;

    export interface RotateOwnerArgs {
      newOwner: __gh_client_contract.FixedBytes<32>;
    }
    export type RotateOwnerResult = void;

    export type DeclaredException = {
      kind: "declared";
      name: "WalletError";
      selector: 0x1d24059f5e40e29dn;
      value: __gh_codegen.permit_wallet$v0_1$WalletError;
    };
    export type Exception =
      __gh_client_contract.ContractException<DeclaredException>;
  }
}

export namespace SignedOp {
  export namespace v0_2 {
    export interface ExecuteSignedOpArgs {
      op: __gh_codegen.thruput_signed_op_if$v0_1$Operation<__gh_codegen.permit_wallet$v0_1$WalletRequest>;
      signature: __gh_client_contract.FixedBytes<64>;
    }
    export type ExecuteSignedOpResult = __gh_client_contract.SignedToken<
      __gh_client_contract.AnyOf<{
        DeleteAllowanceGrant: __gh_codegen.thruput_erc20_permit_if$v0_1$DeleteAllowanceGrant;
        PermitGrant: __gh_codegen.thruput_erc20_permit_if$v0_1$PermitGrant;
      }>
    >;

    export type DeclaredException = {
      kind: "declared";
      name: "SignedOpError";
      selector: 0xd7c6325a55793b51n;
      value: __gh_codegen.thruput_signed_op_if$v0_1$error$SignedOpError;
    };
    export type Exception =
      __gh_client_contract.ContractException<DeclaredException>;
  }
}

export const spec: __gh_client_contract.ContractSpec = {
  interfaces: [
    {
      name: __gh_s("PermitWallet"),
      vers: __gh_s("0.1.0"),
      throws: [
        {
          selector: 0x1d24059f5e40e29dn,
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("permit-wallet"),
                major: __gh_s("0.1"),
                module_path: __gh_s("permit_wallet"),
                declared: __gh_s("WalletError"),
              },
              args: [],
            },
          },
        },
      ],
      methods: [
        {
          name: __gh_s("initialize"),
          args: [
            {
              name: __gh_s("administrator"),
              ty: { v: __gh_contract_spec.ContractTypeKind.Address },
            },
            {
              name: __gh_s("owner"),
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
          name: __gh_s("owner"),
          args: [],
          return_type: {
            v: __gh_contract_spec.ContractTypeKind.Array,
            array: {
              element: { v: __gh_contract_spec.ContractTypeKind.U8 },
              len: 32n,
            },
          },
          effect: __gh_client_contract.ContractMethodEffect.EffectReadOnly,
        },
        {
          name: __gh_s("prune"),
          args: [
            {
              name: __gh_s("block_expiry_height"),
              ty: { v: __gh_contract_spec.ContractTypeKind.I64 },
            },
            {
              name: __gh_s("nonce"),
              ty: { v: __gh_contract_spec.ContractTypeKind.U64 },
            },
          ],
          return_type: { v: __gh_contract_spec.ContractTypeKind.Void },
          effect: null,
        },
        {
          name: __gh_s("rotate_owner"),
          args: [
            {
              name: __gh_s("new_owner"),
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
      ],
    },
    {
      name: __gh_s("SignedOp"),
      vers: __gh_s("0.2.0"),
      throws: [
        {
          selector: 0xd7c6325a55793b51n,
          ty: {
            v: __gh_contract_spec.ContractTypeKind.Named,
            named: {
              name: {
                crate_name: __gh_s("thruput-signed-op-if"),
                major: __gh_s("0.1"),
                module_path: __gh_s("thruput_signed_op_if::error"),
                declared: __gh_s("SignedOpError"),
              },
              args: [],
            },
          },
        },
      ],
      methods: [
        {
          name: __gh_s("execute_signed_op"),
          args: [
            {
              name: __gh_s("op"),
              ty: {
                v: __gh_contract_spec.ContractTypeKind.Named,
                named: {
                  name: {
                    crate_name: __gh_s("thruput-signed-op-if"),
                    major: __gh_s("0.1"),
                    module_path: __gh_s("thruput_signed_op_if"),
                    declared: __gh_s("Operation"),
                  },
                  args: [
                    {
                      v: __gh_contract_spec.ContractTypeKind.Named,
                      named: {
                        name: {
                          crate_name: __gh_s("permit-wallet"),
                          major: __gh_s("0.1"),
                          module_path: __gh_s("permit_wallet"),
                          declared: __gh_s("WalletRequest"),
                        },
                        args: [],
                      },
                    },
                  ],
                },
              },
            },
            {
              name: __gh_s("signature"),
              ty: {
                v: __gh_contract_spec.ContractTypeKind.Array,
                array: {
                  element: { v: __gh_contract_spec.ContractTypeKind.U8 },
                  len: 64n,
                },
              },
            },
          ],
          return_type: {
            v: __gh_contract_spec.ContractTypeKind.SignedToken,
            signed_token_payload: {
              v: __gh_contract_spec.ContractTypeKind.AnyOf,
              any_of: [
                {
                  v: __gh_contract_spec.ContractTypeKind.Named,
                  named: {
                    name: {
                      crate_name: __gh_s("thruput-erc20-permit-if"),
                      major: __gh_s("0.1"),
                      module_path: __gh_s("thruput_erc20_permit_if"),
                      declared: __gh_s("DeleteAllowanceGrant"),
                    },
                    args: [],
                  },
                },
                {
                  v: __gh_contract_spec.ContractTypeKind.Named,
                  named: {
                    name: {
                      crate_name: __gh_s("thruput-erc20-permit-if"),
                      major: __gh_s("0.1"),
                      module_path: __gh_s("thruput_erc20_permit_if"),
                      declared: __gh_s("PermitGrant"),
                    },
                    args: [],
                  },
                },
              ],
            },
          },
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
          crate_name: __gh_s("permit-wallet"),
          major: __gh_s("0.1"),
          module_path: __gh_s("permit_wallet"),
          declared: __gh_s("WalletError"),
        },
        variants: [
          { name: __gh_s("AlreadyInitialized"), value: 1n },
          { name: __gh_s("NotAdministrator"), value: 2n },
        ],
      },
    },
    {
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefUnion,
      union_def: {
        name: {
          crate_name: __gh_s("permit-wallet"),
          major: __gh_s("0.1"),
          module_path: __gh_s("permit_wallet"),
          declared: __gh_s("WalletRequest"),
        },
        type_params: [],
        cases: [
          {
            name: __gh_s("Permit"),
            discriminant: 0n,
            case_type: {
              v: __gh_contract_spec.ContractUnionCaseKind.UnionCaseTuple,
              tuple: [
                {
                  v: __gh_contract_spec.ContractTypeKind.Named,
                  named: {
                    name: {
                      crate_name: __gh_s("thruput-erc20-permit-if"),
                      major: __gh_s("0.1"),
                      module_path: __gh_s("thruput_erc20_permit_if"),
                      declared: __gh_s("PermitRequest"),
                    },
                    args: [],
                  },
                },
              ],
            },
          },
          {
            name: __gh_s("DeleteAllowance"),
            discriminant: 1n,
            case_type: {
              v: __gh_contract_spec.ContractUnionCaseKind.UnionCaseTuple,
              tuple: [
                {
                  v: __gh_contract_spec.ContractTypeKind.Named,
                  named: {
                    name: {
                      crate_name: __gh_s("thruput-erc20-permit-if"),
                      major: __gh_s("0.1"),
                      module_path: __gh_s("thruput_erc20_permit_if"),
                      declared: __gh_s("DeleteAllowanceRequest"),
                    },
                    args: [],
                  },
                },
              ],
            },
          },
        ],
      },
    },
    {
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefStruct,
      struct_def: {
        name: {
          crate_name: __gh_s("thruput-erc20-permit-if"),
          major: __gh_s("0.1"),
          module_path: __gh_s("thruput_erc20_permit_if"),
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
          crate_name: __gh_s("thruput-erc20-permit-if"),
          major: __gh_s("0.1"),
          module_path: __gh_s("thruput_erc20_permit_if"),
          declared: __gh_s("DeleteAllowanceRequest"),
        },
        type_params: [],
        fields: [
          {
            name: __gh_s("token"),
            ty: { v: __gh_contract_spec.ContractTypeKind.Address },
          },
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
          crate_name: __gh_s("thruput-erc20-permit-if"),
          major: __gh_s("0.1"),
          module_path: __gh_s("thruput_erc20_permit_if"),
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
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefStruct,
      struct_def: {
        name: {
          crate_name: __gh_s("thruput-erc20-permit-if"),
          major: __gh_s("0.1"),
          module_path: __gh_s("thruput_erc20_permit_if"),
          declared: __gh_s("PermitRequest"),
        },
        type_params: [],
        fields: [
          {
            name: __gh_s("token"),
            ty: { v: __gh_contract_spec.ContractTypeKind.Address },
          },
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
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefStruct,
      struct_def: {
        name: {
          crate_name: __gh_s("thruput-signed-op-if"),
          major: __gh_s("0.1"),
          module_path: __gh_s("thruput_signed_op_if"),
          declared: __gh_s("Operation"),
        },
        type_params: [__gh_s("T")],
        fields: [
          {
            name: __gh_s("block_expiry_height"),
            ty: { v: __gh_contract_spec.ContractTypeKind.I64 },
          },
          {
            name: __gh_s("nonce"),
            ty: { v: __gh_contract_spec.ContractTypeKind.U64 },
          },
          {
            name: __gh_s("body"),
            ty: {
              v: __gh_contract_spec.ContractTypeKind.Encoded,
              encoded_inner: {
                v: __gh_contract_spec.ContractTypeKind.TypeParam,
                type_param: __gh_s("T"),
              },
            },
          },
        ],
      },
    },
    {
      v: __gh_contract_spec.ContractTypeDefKind.TypeDefEnum,
      enum_def: {
        name: {
          crate_name: __gh_s("thruput-signed-op-if"),
          major: __gh_s("0.1"),
          module_path: __gh_s("thruput_signed_op_if::error"),
          declared: __gh_s("SignedOpError"),
        },
        variants: [
          { name: __gh_s("InvalidSignature"), value: 1n },
          { name: __gh_s("Expired"), value: 2n },
          { name: __gh_s("AlreadyConsumed"), value: 3n },
          { name: __gh_s("MalformedBody"), value: 4n },
          { name: __gh_s("NotYetExpired"), value: 5n },
        ],
      },
    },
  ],
  events: [],
};

const __gh_codecs = __gh_client_contract.createContractCodecContext(
  spec.type_defs,
);

export const PermitWallet = {
  v0_1: {
    initialize: __gh_client_contract.defineContractMethod<
      PermitWallet.v0_1.InitializeArgs,
      PermitWallet.v0_1.InitializeResult,
      PermitWallet.v0_1.DeclaredException
    >({
      interfaceName: "PermitWallet",
      interfaceVersion: "0.1.0",
      abiName: "initialize",
      publicName: "initialize",
      entrypoint: __gh_entrypoints.PermitWallet.v0_1.initialize,
      effect: spec.interfaces[0]!.methods[0]!.effect,
      args: [
        {
          abiName: "administrator",
          publicName: "administrator",
          type: spec.interfaces[0]!.methods[0]!.args[0]!.ty,
        },
        {
          abiName: "owner",
          publicName: "owner",
          type: spec.interfaces[0]!.methods[0]!.args[1]!.ty,
        },
      ],
      returnType: spec.interfaces[0]!.methods[0]!.return_type,
      throws: [
        {
          selector: 0x1d24059f5e40e29dn,
          name: "WalletError",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    /** Declared effect: readOnly. Author declaration; not compiler/runtime enforced. */
    owner: __gh_client_contract.defineContractMethod<
      PermitWallet.v0_1.OwnerArgs,
      PermitWallet.v0_1.OwnerResult,
      PermitWallet.v0_1.DeclaredException
    >({
      interfaceName: "PermitWallet",
      interfaceVersion: "0.1.0",
      abiName: "owner",
      publicName: "owner",
      entrypoint: __gh_entrypoints.PermitWallet.v0_1.owner,
      effect: spec.interfaces[0]!.methods[1]!.effect,
      args: [],
      returnType: spec.interfaces[0]!.methods[1]!.return_type,
      throws: [
        {
          selector: 0x1d24059f5e40e29dn,
          name: "WalletError",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    prune: __gh_client_contract.defineContractMethod<
      PermitWallet.v0_1.PruneArgs,
      PermitWallet.v0_1.PruneResult,
      PermitWallet.v0_1.DeclaredException
    >({
      interfaceName: "PermitWallet",
      interfaceVersion: "0.1.0",
      abiName: "prune",
      publicName: "prune",
      entrypoint: __gh_entrypoints.PermitWallet.v0_1.prune,
      effect: spec.interfaces[0]!.methods[2]!.effect,
      args: [
        {
          abiName: "block_expiry_height",
          publicName: "blockExpiryHeight",
          type: spec.interfaces[0]!.methods[2]!.args[0]!.ty,
        },
        {
          abiName: "nonce",
          publicName: "nonce",
          type: spec.interfaces[0]!.methods[2]!.args[1]!.ty,
        },
      ],
      returnType: spec.interfaces[0]!.methods[2]!.return_type,
      throws: [
        {
          selector: 0x1d24059f5e40e29dn,
          name: "WalletError",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
    rotateOwner: __gh_client_contract.defineContractMethod<
      PermitWallet.v0_1.RotateOwnerArgs,
      PermitWallet.v0_1.RotateOwnerResult,
      PermitWallet.v0_1.DeclaredException
    >({
      interfaceName: "PermitWallet",
      interfaceVersion: "0.1.0",
      abiName: "rotate_owner",
      publicName: "rotateOwner",
      entrypoint: __gh_entrypoints.PermitWallet.v0_1.rotateOwner,
      effect: spec.interfaces[0]!.methods[3]!.effect,
      args: [
        {
          abiName: "new_owner",
          publicName: "newOwner",
          type: spec.interfaces[0]!.methods[3]!.args[0]!.ty,
        },
      ],
      returnType: spec.interfaces[0]!.methods[3]!.return_type,
      throws: [
        {
          selector: 0x1d24059f5e40e29dn,
          name: "WalletError",
          type: spec.interfaces[0]!.throws[0]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
  },
} as const;

export const SignedOp = {
  v0_2: {
    executeSignedOp: __gh_client_contract.defineContractMethod<
      SignedOp.v0_2.ExecuteSignedOpArgs,
      SignedOp.v0_2.ExecuteSignedOpResult,
      SignedOp.v0_2.DeclaredException
    >({
      interfaceName: "SignedOp",
      interfaceVersion: "0.2.0",
      abiName: "execute_signed_op",
      publicName: "executeSignedOp",
      entrypoint: __gh_entrypoints.SignedOp.v0_2.executeSignedOp,
      effect: spec.interfaces[1]!.methods[0]!.effect,
      args: [
        {
          abiName: "op",
          publicName: "op",
          type: spec.interfaces[1]!.methods[0]!.args[0]!.ty,
        },
        {
          abiName: "signature",
          publicName: "signature",
          type: spec.interfaces[1]!.methods[0]!.args[1]!.ty,
        },
      ],
      returnType: spec.interfaces[1]!.methods[0]!.return_type,
      throws: [
        {
          selector: 0xd7c6325a55793b51n,
          name: "SignedOpError",
          type: spec.interfaces[1]!.throws[0]!.ty,
        },
      ],
      codecs: __gh_codecs,
    }),
  },
} as const;

/** Sign the operations this contract's `SignedOp.execute_signed_op` verifies. */
export const signedOperation =
  __gh_signed_op.defineSignedOperation<__gh_codegen.permit_wallet$v0_1$WalletRequest>(
    { spec },
  );

export const permit_wallet = {
  v0_1: {
    WalletError: {
      AlreadyInitialized: 1n,
      NotAdministrator: 2n,
    },
  },
} as const;

export const thruput_signed_op_if = {
  v0_1: {
    error: {
      SignedOpError: {
        InvalidSignature: 1n,
        Expired: 2n,
        AlreadyConsumed: 3n,
        MalformedBody: 4n,
        NotYetExpired: 5n,
      },
    },
  },
} as const;

// The types the namespaces above refer to, under names no declaration can capture.
export namespace __gh_codegen {
  export type permit_wallet$v0_1$WalletError = permit_wallet.v0_1.WalletError;
  export type permit_wallet$v0_1$WalletRequest =
    permit_wallet.v0_1.WalletRequest;
  export type thruput_erc20_permit_if$v0_1$DeleteAllowanceGrant =
    thruput_erc20_permit_if.v0_1.DeleteAllowanceGrant;
  export type thruput_erc20_permit_if$v0_1$DeleteAllowanceRequest =
    thruput_erc20_permit_if.v0_1.DeleteAllowanceRequest;
  export type thruput_erc20_permit_if$v0_1$PermitGrant =
    thruput_erc20_permit_if.v0_1.PermitGrant;
  export type thruput_erc20_permit_if$v0_1$PermitRequest =
    thruput_erc20_permit_if.v0_1.PermitRequest;
  export type thruput_signed_op_if$v0_1$Operation<T> =
    thruput_signed_op_if.v0_1.Operation<T>;
  export type thruput_signed_op_if$v0_1$error$SignedOpError =
    thruput_signed_op_if.v0_1.error.SignedOpError;
}
