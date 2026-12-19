// @generated
// This file was automatically generated and should not be edited.

@_exported import ApolloAPI
@_spi(Execution) @_spi(Unsafe) import ApolloAPI

extension MoltisAPI {
  nonisolated struct SaveProviderKeyMutation: GraphQLMutation {
    static let operationName: String = "SaveProviderKey"
    static let operationDocument: ApolloAPI.OperationDocument = .init(
      definition: .init(
        #"mutation SaveProviderKey($input: JSON!) { providers { __typename saveKey(input: $input) { __typename ok } } }"#
      ))

    public var input: JSON

    public init(input: JSON) {
      self.input = input
    }

    @_spi(Unsafe) public var __variables: Variables? { ["input": input] }

    nonisolated struct Data: MoltisAPI.SelectionSet {
      let __data: DataDict
      init(_dataDict: DataDict) { __data = _dataDict }

      static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.MutationRoot }
      static var __selections: [ApolloAPI.Selection] { [
        .field("providers", Providers.self),
      ] }
      static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
        SaveProviderKeyMutation.Data.self
      ] }

      var providers: Providers { __data["providers"] }

      /// Providers
      ///
      /// Parent Type: `ProviderMutation`
      nonisolated struct Providers: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.ProviderMutation }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("saveKey", SaveKey.self, arguments: ["input": .variable("input")]),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          SaveProviderKeyMutation.Data.Providers.self
        ] }

        var saveKey: SaveKey { __data["saveKey"] }

        /// Providers.SaveKey
        ///
        /// Parent Type: `BoolResult`
        nonisolated struct SaveKey: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.BoolResult }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("ok", Bool.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            SaveProviderKeyMutation.Data.Providers.SaveKey.self
          ] }

          var ok: Bool { __data["ok"] }
        }
      }
    }
  }

}